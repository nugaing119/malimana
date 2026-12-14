import AVFoundation
import CoreMedia
import Foundation
import Speech
import Translation

struct WorkerMessage: Encodable {
    let kind: String
    var language: String? = nil
    var target: String? = nil
    var text: String? = nil
    var endMs: UInt64? = nil
}

enum WorkerError: Error { case partialFrame, invalidFrame, incompatibleFormat, inputOverrun }
let outputLock = NSLock()

func writeMessage(_ message: WorkerMessage) throws {
    var data = try JSONEncoder().encode(message)
    data.append(0x0A)
    outputLock.lock()
    defer { outputLock.unlock() }
    try FileHandle.standardOutput.write(contentsOf: data)
}

func readBytes(_ count: Int, allowEnd: Bool = false) throws -> Data? {
    var data = Data()
    while data.count < count {
        guard let chunk = try FileHandle.standardInput.read(upToCount: count - data.count), !chunk.isEmpty else {
            if allowEnd && data.isEmpty { return nil }
            throw WorkerError.partialFrame
        }
        data.append(chunk)
    }
    return data
}

@available(macOS 26.0, *)
func stream(locale: Locale, language: String) async throws {
    let transcriber = SpeechTranscriber(
        locale: locale, transcriptionOptions: [], reportingOptions: [.volatileResults, .fastResults],
        attributeOptions: [.audioTimeRange]
    )
    let analyzer = SpeechAnalyzer(modules: [transcriber])
    let native = AVAudioFormat(standardFormatWithSampleRate: 16000, channels: 1)!
    guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber], considering: native),
          format.sampleRate == 16000, format.channelCount == 1,
          [.pcmFormatInt16, .pcmFormatFloat32].contains(format.commonFormat) else {
        throw WorkerError.incompatibleFormat
    }
    let (input, writer) = AsyncStream<AnalyzerInput>.makeStream(bufferingPolicy: .bufferingOldest(128))
    try await analyzer.prepareToAnalyze(in: format)
    try await analyzer.start(inputSequence: input)
    try writeMessage(WorkerMessage(kind: "ready", language: language))

    let reader = Task.detached {
        defer { writer.finish() }
        while let header = try readBytes(4, allowEnd: true) {
            let count = header.withUnsafeBytes { Int(UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self))) }
            guard (1...16000).contains(count), let pcm = try readBytes(count * 2),
                  let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(count)) else {
                throw WorkerError.invalidFrame
            }
            buffer.frameLength = AVAudioFrameCount(count)
            if let channel = buffer.int16ChannelData?[0] {
                pcm.copyBytes(to: UnsafeMutableRawBufferPointer(start: channel, count: pcm.count))
            } else if let channel = buffer.floatChannelData?[0] {
                pcm.withUnsafeBytes { samples in
                    for index in 0..<count {
                        let bits = samples.loadUnaligned(fromByteOffset: index * 2, as: Int16.self)
                        channel[index] = Float(Int16(littleEndian: bits)) / 32768.0
                    }
                }
            }
            guard case .enqueued = writer.yield(AnalyzerInput(buffer: buffer)) else {
                throw WorkerError.inputOverrun
            }
        }
    }
    let results = Task {
        do {
            for try await result in transcriber.results {
                let end = result.range.end.seconds
                guard end.isFinite && end >= 0 else { continue }
                try writeMessage(WorkerMessage(
                    kind: result.isFinal ? "final" : "preview", text: String(result.text.characters),
                    endMs: UInt64((end * 1000).rounded())
                ))
            }
        } catch {
            try? writeMessage(WorkerMessage(kind: "failed"))
            throw error
        }
    }
    do {
        try await reader.value
        try await analyzer.finalizeAndFinishThroughEndOfInput()
        try await results.value
        try writeMessage(WorkerMessage(kind: "finished"))
    } catch {
        await analyzer.cancelAndFinishNow()
        throw error
    }
}

@available(macOS 26.0, *)
func translationReady(language: String, target: String) async throws -> Bool {
    let status = await LanguageAvailability().status(
        from: Locale.Language(identifier: language), to: Locale.Language(identifier: target)
    )
    switch status {
    case .installed:
        return true
    case .supported:
        try writeMessage(WorkerMessage(kind: "translation_missing", language: language, target: target))
    default:
        try writeMessage(WorkerMessage(kind: "translation_unavailable", language: language, target: target))
    }
    return false
}

@available(macOS 26.0, *)
func translateLines(language: String, target: String) async throws {
    let session = TranslationSession(
        installedSource: Locale.Language(identifier: language), target: Locale.Language(identifier: target)
    )
    try writeMessage(WorkerMessage(kind: "ready", language: language, target: target))
    while let line = readLine() {
        do {
            let request = try JSONDecoder().decode(String.self, from: Data(line.utf8))
            let result = try await session.translate(request)
            try writeMessage(WorkerMessage(kind: "translated", text: result.targetText))
        } catch {
            try writeMessage(WorkerMessage(kind: "translation_failed"))
        }
    }
}

@main struct Worker {
    static func main() async {
        do {
            guard #available(macOS 26.0, *) else {
                try writeMessage(WorkerMessage(kind: "unsupported_os"))
                return
            }
            let arguments = Array(CommandLine.arguments.dropFirst())
            let statusRequested = arguments.first == "--status"
            let translateRequested = arguments.first == "--translate"
            let languageArguments = statusRequested || translateRequested ? arguments.dropFirst() : arguments[...]
            let language = languageArguments.first ?? "ko"
            let target = languageArguments.dropFirst().first
            let identifiers = ["ko": "ko-KR", "en": "en-US"]
            if let target, identifiers[target] == nil || target == language {
                try writeMessage(WorkerMessage(kind: "translation_unavailable", language: language, target: target))
                return
            }
            if translateRequested {
                guard let target, try await translationReady(language: language, target: target) else { return }
                try await translateLines(language: language, target: target)
                return
            }
            guard SpeechTranscriber.isAvailable,
                  let identifier = identifiers[language],
                  let preferred = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: identifier)) else {
                try writeMessage(WorkerMessage(kind: "unavailable"))
                return
            }
            let installed = await SpeechTranscriber.installedLocales
            guard let locale = installed.first(where: { $0 == preferred }) ?? installed.first(where: {
                $0.language.languageCode?.identifier == language
            }) else {
                try writeMessage(WorkerMessage(kind: "model_missing", language: language))
                return
            }
            if statusRequested {
                if let target, try await !translationReady(language: language, target: target) { return }
                try writeMessage(WorkerMessage(kind: "ready", language: language, target: target))
            } else {
                try await stream(locale: locale, language: language)
            }
        } catch {
            try? writeMessage(WorkerMessage(kind: "failed"))
            exit(1)
        }
    }
}

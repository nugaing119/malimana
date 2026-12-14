// Batch worker for the normalized 16 kHz mono WAV produced by malimana.
#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#include <sherpa-onnx/c-api/c-api.h>
#include <cmath>
#include <algorithm>
#include <array>
#include <string>
#include <vector>

static constexpr size_t frame_samples = 320;

static double frame_rms(const float *samples, size_t count) {
    double energy = 0;
    for (size_t i = 0; i < count; ++i) energy += samples[i] * samples[i];
    return std::sqrt(energy / count);
}

class NoiseFloor {
    // 100 frames track about two seconds of local room noise.
    std::array<double, 100> history{};
    size_t next = 0;
    size_t filled = 0;
public:
    void observe(double rms) {
        history[next] = rms;
        next = (next + 1) % history.size();
        filled = std::min(filled + 1, history.size());
    }
    double level() const {
        auto sorted = history;
        const size_t low = (filled - 1) / 10;
        std::nth_element(sorted.begin(), sorted.begin() + low, sorted.begin() + filled);
        return sorted[low];
    }
};

// Group 20 ms frames at quiet boundaries. Offsets refer to input samples, not token alignment.
class Decoder {
    const SherpaOnnxOfflineRecognizer *recognizer;
    NSMutableArray *rows;
    std::vector<float> samples;
    int64_t position = 0;
    size_t last_voice = 0;
    double recent_rms = 0;
    NoiseFloor noise;
#ifdef MALIMANA_QWEN_LANGUAGE
    const char *language = nullptr;
#endif
public:
    Decoder(const SherpaOnnxOfflineRecognizer *r, NSMutableArray *out) : recognizer(r), rows(out) {}
#ifdef MALIMANA_QWEN_LANGUAGE
    void set_language(const char *value) { language = value; }
#endif
    void seed_noise(const float *samples, size_t count) {
        // Use the first block so an utterance at time zero cannot set the initial floor alone.
        for (size_t i = 0; i < count; i += frame_samples)
            noise.observe(frame_rms(samples + i, std::min(frame_samples, count - i)));
    }
    bool frame(const float *p, size_t n) {
        const double rms = frame_rms(p, n);
        // Follow the local level and release during a pause, even inside one read buffer.
        recent_rms = std::max(rms, recent_rms * 0.65);
        const double relative_level = std::clamp(recent_rms * 0.05, 2.0 / 32768, 0.01);
        // Keep the room-noise estimate across utterances so a pause does not
        // turn into speech when the short-term peak decays.
        const double noise_floor = noise.level();
        noise.observe(rms);
        const double threshold = std::max(relative_level, 2.0 * noise_floor);
        // In audible background noise, require a longer pause to avoid cutting
        // low-energy syllables. Keep quick splits across digitized silence.
        const size_t pause_samples = noise_floor > 2.0 / 32768 ? 6400 : 3840;
        const bool voiced = rms > threshold;
        samples.insert(samples.end(),p,p+n);
        position += n;
        if (voiced) last_voice = samples.size();
        if (!last_voice) {
            if (samples.size()>1600) samples.erase(samples.begin(),samples.end()-1600);
        } else if (samples.size()-last_voice>=pause_samples || samples.size()>=24*16000) {
            return flush();
        }
        return true;
    }
    bool flush() {
        if (!last_voice) return true;
        const auto count = std::min(samples.size(),last_voice+1600);
        const int64_t begin = position-static_cast<int64_t>(samples.size());
        const auto *stream = SherpaOnnxCreateOfflineStream(recognizer);
        if (!stream) return false;
#ifdef MALIMANA_QWEN_LANGUAGE
        SherpaOnnxOfflineStreamSetOption(stream, "language", language);
#endif
        // Scale this utterance for inference only. Playback and offsets retain source PCM.
        float peak = 0;
        for (size_t i = 0; i < count; ++i) peak = std::max(peak, std::abs(samples[i]));
        if (peak > 0 && peak < 0.2f) {
            const float gain = std::min(128.0f, 0.4f / peak);
            for (size_t i = 0; i < count; ++i) samples[i] *= gain;
        }
        SherpaOnnxAcceptWaveformOffline(stream,16000,samples.data(),static_cast<int32_t>(count));
        SherpaOnnxDecodeOfflineStream(recognizer,stream);
        const auto *r=SherpaOnnxGetOfflineStreamResult(stream);
        bool ok = r && r->text;
        if (ok) {
            NSString *text=[NSString stringWithUTF8String:r->text];
            if ([text hasPrefix:@"language "]) {
                NSRange tag=[text rangeOfString:@"<asr_text>"];
                if (tag.location!=NSNotFound && tag.location<64) text=[text substringFromIndex:NSMaxRange(tag)];
            }
            text=[text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
            if (text.length) [rows addObject:@{@"offsets":@{@"from":@(begin/16),@"to":@((begin+static_cast<int64_t>(count))/16)},@"text":text}];
        }
        if (r) SherpaOnnxDestroyOfflineRecognizerResult(r);
        SherpaOnnxDestroyOfflineStream(stream);
        // A new speaker may start on the very next frame. Preserve unused quiet
        // padding after this utterance; ASR needs the same lead-in after a split.
        const size_t lead_in = std::min<size_t>(1600, samples.size() - count);
        samples.erase(samples.begin(), samples.end() - lead_in);
        last_voice = 0;
        recent_rms = 0;
        return ok;
    }
};

int main(int argc, const char **argv) {
    @autoreleasepool {
#ifdef MALIMANA_QWEN_LANGUAGE
        if (argc!=5) return 2;
        NSString *language_code = [NSString stringWithUTF8String:argv[4]];
        const char *language = nullptr;
        if ([language_code isEqualToString:@"ko"]) language = "Korean";
        if ([language_code isEqualToString:@"en"]) language = "English";
        if (!language) return 2;
#else
        if (argc!=4) return 2;
#endif
        const std::string dir=argv[1];
        const std::string conv=dir+"/conv_frontend.onnx", enc=dir+"/encoder.int8.onnx",
            dec=dir+"/decoder.int8.onnx", tok=dir+"/tokenizer";
        SherpaOnnxOfflineRecognizerConfig c={};
        c.feat_config.sample_rate=16000; c.feat_config.feature_dim=128;
        c.model_config.num_threads=4; c.model_config.provider="cpu";
        c.decoding_method="greedy_search";
        auto &q=c.model_config.qwen3_asr;
        q.conv_frontend=conv.c_str(); q.encoder=enc.c_str(); q.decoder=dec.c_str(); q.tokenizer=tok.c_str();
        q.max_total_len=512; q.max_new_tokens=256; q.temperature=0.000001f; q.top_p=0.8f; q.seed=42;
        NSError *error=nil;
        NSURL *url=[NSURL fileURLWithPath:[NSString stringWithUTF8String:argv[2]]];
        AVAudioFile *file=[[AVAudioFile alloc] initForReading:url commonFormat:AVAudioPCMFormatFloat32 interleaved:NO error:&error];
        if (!file || file.processingFormat.sampleRate!=16000 || file.processingFormat.channelCount!=1) return 3;
        const auto *r=SherpaOnnxCreateOfflineRecognizer(&c);
        if (!r) return 4;
        NSMutableArray *rows=[NSMutableArray array];
        Decoder decoder(r,rows);
#ifdef MALIMANA_QWEN_LANGUAGE
        decoder.set_language(language);
#endif
        AVAudioPCMBuffer *block=[[AVAudioPCMBuffer alloc] initWithPCMFormat:file.processingFormat frameCapacity:16000];
        bool ok=true;
        bool first_block = true;
        while (file.framePosition<file.length && ok) {
            @autoreleasepool {
                if (![file readIntoBuffer:block error:&error] || !block.frameLength) {ok=false;break;}
                if (first_block) {
                    decoder.seed_noise(block.floatChannelData[0], block.frameLength);
                    first_block = false;
                }
                for (size_t i = 0; i < block.frameLength && ok; i += frame_samples)
                    ok = decoder.frame(block.floatChannelData[0] + i, std::min<size_t>(frame_samples, block.frameLength - i));
            }
        }
        ok=ok && decoder.flush();
        SherpaOnnxDestroyOfflineRecognizer(r);
        if (!ok) return 5;
        NSString *settings = [NSString stringWithFormat:
            @"local-rms-v3, greedy_search, threads=%d, max_total=%d, max_new=%d, temp=%.8g, top_p=%.8g, seed=%d",
            c.model_config.num_threads, q.max_total_len, q.max_new_tokens, q.temperature, q.top_p, q.seed];
#ifdef MALIMANA_QWEN_LANGUAGE
        settings = [settings stringByAppendingFormat:@", language=%@", language_code];
#endif
        NSData *data=[NSJSONSerialization dataWithJSONObject:@{
            @"settings":settings,@"result":@{@"language":
#ifdef MALIMANA_QWEN_LANGUAGE
                language_code
#else
                @"auto"
#endif
            },@"transcription":rows} options:0 error:&error];
        return data && [data writeToFile:[NSString stringWithUTF8String:argv[3]] options:0 error:&error] ? 0 : 6;
    }
}

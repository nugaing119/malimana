#include "whisper.h"

#include <algorithm>
#include <array>
#include <cctype>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <memory>
#include <string>
#include <vector>

namespace {
constexpr uint32_t max_samples = 8 * WHISPER_SAMPLE_RATE;
constexpr uint32_t short_reply_flag = 1u << 31;
constexpr auto short_reply_budget = std::chrono::seconds(1);
constexpr std::size_t max_reply_bytes = 16 * 1024;
constexpr int max_transcript_tokens = 192;
constexpr float short_voiced_ms = 500.0f;
constexpr float short_voice_min_logprob = -1.0f;

bool deadline_elapsed(void *data) {
    return std::chrono::steady_clock::now() >=
        *static_cast<const std::chrono::steady_clock::time_point *>(data);
}

uint32_t read_le(const unsigned char *bytes) {
    return uint32_t(bytes[0]) | uint32_t(bytes[1]) << 8 |
           uint32_t(bytes[2]) << 16 | uint32_t(bytes[3]) << 24;
}

bool reliable_segment(whisper_context *model, int segment, float voiced_ms) {
    int text_tokens = 0;
    float logprob = 0.0f;
    for (int token = 0; token < whisper_full_n_tokens(model, segment); ++token) {
        if (whisper_full_get_token_id(model, segment, token) < whisper_token_eot(model)) {
            ++text_tokens;
            logprob += whisper_full_get_token_data(model, segment, token).plog;
        }
    }
    // A decoder that hits the token limit can return an unfinished repetition.
    // Keep confident short answers while rejecting guesses from clipped speech.
    return text_tokens > 0 && text_tokens < max_transcript_tokens &&
        (voiced_ms > short_voiced_ms || logprob / text_tokens >= short_voice_min_logprob);
}

// An English or Korean space-delimited word may occupy several Whisper
// tokens. Apply the window boundary to the word so UTF-8 and syllables
// are not cut at a token boundary.
std::string transcript_text(whisper_context *model, float voiced_ms, uint32_t from_ms, uint32_t until_ms) {
    std::string result;
    std::string word;
    int64_t start = -1;
    int64_t end = -1;
    auto append_word = [&] {
        if (start >= 0 && end >= start) {
            const auto midpoint_ms = (start + end) * 5;
            if (midpoint_ms >= from_ms && (!until_ms || midpoint_ms < until_ms)) {
                result += word;
            }
        }
        word.clear();
        start = end = -1;
    };
    for (int segment = 0; segment < whisper_full_n_segments(model); segment++) {
        if (!reliable_segment(model, segment, voiced_ms)) {
            continue;
        }
        if (!from_ms && !until_ms) {
            result += whisper_full_get_segment_text(model, segment);
            continue;
        }
        for (int token = 0; token < whisper_full_n_tokens(model, segment); token++) {
            if (whisper_full_get_token_id(model, segment, token) >= whisper_token_eot(model)) {
                continue;
            }
            const char *text = whisper_full_get_token_text(model, segment, token);
            if (!text || !*text) {
                continue;
            }
            if (std::isspace(static_cast<unsigned char>(*text)) && !word.empty()) {
                append_word();
            }
            word += text;
            const auto timing = whisper_full_get_token_data(model, segment, token);
            if (timing.t0 >= 0 && timing.t1 >= timing.t0) {
                start = start < 0 ? timing.t0 : std::min(start, timing.t0);
                end = std::max(end, timing.t1);
            }
        }
        append_word();
    }
    return result;
}

bool write_reply(const std::string &text) {
    if (text.size() > max_reply_bytes) {
        return false;
    }
    const auto size = static_cast<uint32_t>(text.size());
    const std::array<char, 4> prefix{
        static_cast<char>(size), static_cast<char>(size >> 8),
        static_cast<char>(size >> 16), static_cast<char>(size >> 24)};
    return static_cast<bool>(
        std::cout.write(prefix.data(), prefix.size()).write(text.data(), text.size()).flush());
}
}  // namespace

// A session owns one Whisper context. The app sends 16 kHz mono PCM16 in
// length-prefixed messages, received and decoded entirely in memory.
int main(int argc, char **argv) {
    const bool has_glossary = argc == 5 && std::strcmp(argv[4], "--glossary") == 0;
    if ((argc != 4 && !has_glossary) || (std::strcmp(argv[2], "en") != 0 && std::strcmp(argv[2], "ko") != 0)) {
        return 2;
    }
    std::unique_ptr<whisper_context, decltype(&whisper_free)> model(
        whisper_init_from_file_with_params(argv[1], whisper_context_default_params()),
        whisper_free);
    if (!model) {
        return 3;
    }
    auto vad_config = whisper_vad_default_context_params();
    vad_config.n_threads = 1;
    std::unique_ptr<whisper_vad_context, decltype(&whisper_vad_free)> vad(
        whisper_vad_init_from_file_with_params(argv[3], vad_config), whisper_vad_free);
    if (!vad) {
        return 7;
    }
    auto vad_params = whisper_vad_default_params();
    // Silero compares in 32 ms windows with a strict minimum. Five windows
    // satisfy 128 ms and line up with the collector's 160 ms floor.
    vad_params.min_speech_duration_ms = 128;
    auto params = whisper_full_default_params(WHISPER_SAMPLING_GREEDY);
    params.language = argv[2];
    params.n_threads = 4;
    params.greedy.best_of = 1;
    params.temperature_inc = 0.0f;
    params.no_context = true;
    params.no_timestamps = true;
    params.single_segment = true;
    params.suppress_nst = true;
    params.print_progress = false;
    params.print_realtime = false;
    params.print_timestamps = false;
    params.max_tokens = max_transcript_tokens;

    // Both versions support budgeted short-reply requests. MLW6 also receives a glossary.
    if (!std::cout.write(has_glossary ? "MLW6" : "MLW5", 4).flush()) {
        return 4;
    }
    std::vector<whisper_token> glossary_tokens;
    if (has_glossary) {
        std::array<unsigned char, 4> size{};
        if (!std::cin.read(reinterpret_cast<char *>(size.data()), size.size())) {
            return 5;
        }
        const auto count = read_le(size.data());
        if (count == 0 || count > 512) {
            return 5;
        }
        std::string initial_prompt(count, '\0');
        if (!std::cin.read(initial_prompt.data(), count)) {
            return 5;
        }
        glossary_tokens.resize(std::max(1, whisper_n_text_ctx(model.get()) / 2 - 1));
        const auto tokens = whisper_tokenize(model.get(), initial_prompt.c_str(),
            glossary_tokens.data(), static_cast<int>(glossary_tokens.size()));
        if (tokens <= 0) {
            std::cout.write("GLEN", 4).flush();
            return 5;
        }
        params.prompt_tokens = glossary_tokens.data();
        params.prompt_n_tokens = tokens;
        if (!std::cout.write("GLS1", 4).flush()) {
            return 4;
        }
    }
    std::array<unsigned char, 12> prefix{};
    std::vector<unsigned char> bytes;
    std::vector<float> samples;
    while (std::cin.read(reinterpret_cast<char *>(prefix.data()), prefix.size())) {
        const auto request = read_le(prefix.data());
        const bool short_reply = (request & short_reply_flag) != 0;
        const auto count = request & ~short_reply_flag;
        const auto from_ms = read_le(prefix.data() + 4);
        const auto until_ms = read_le(prefix.data() + 8);
        if (count == 0 || count > max_samples || from_ms >= count / 16 ||
            (until_ms && (until_ms <= from_ms || until_ms > count / 16))) {
            return 5;
        }
        bytes.resize(count * 2);
        if (!std::cin.read(reinterpret_cast<char *>(bytes.data()), bytes.size())) {
            return 5;
        }
        samples.resize(count);
        for (uint32_t i = 0; i < count; i++) {
            const auto bits = uint16_t(bytes[2 * i]) | uint16_t(bytes[2 * i + 1]) << 8;
            samples[i] = static_cast<int16_t>(bits) / 32768.0f;
        }
        // Audio energy can come from a hum or a noise floor. Only run the
        // decoder when the independent speech model finds a voiced segment.
        const bool detected = whisper_vad_detect_speech(vad.get(), samples.data(), static_cast<int>(count));
        std::unique_ptr<whisper_vad_segments, decltype(&whisper_vad_free_segments)> regions(
            detected ? whisper_vad_segments_from_probs(vad.get(), vad_params) : nullptr,
            whisper_vad_free_segments);
        if (!regions) {
            if (short_reply && write_reply("")) {
                continue;
            }
            return 8;
        }
        const int region_count = whisper_vad_segments_n_segments(regions.get());
        if (region_count == 0) {
            if (!write_reply("")) {
                return 4;
            }
            continue;
        }
        float voiced_ms = 0.0f;
        for (int region = 0; region < region_count; ++region) {
            voiced_ms += 10.0f * (whisper_vad_segments_get_segment_t1(regions.get(), region) -
                whisper_vad_segments_get_segment_t0(regions.get(), region));
        }
        const bool overlap = from_ms || until_ms;
        auto request_params = params;
        request_params.token_timestamps = overlap;
        request_params.no_timestamps = !overlap;
        auto deadline = std::chrono::steady_clock::now() + short_reply_budget;
        if (short_reply) {
            request_params.abort_callback = deadline_elapsed;
            request_params.abort_callback_user_data = &deadline;
        }
        const auto status = whisper_full(model.get(), request_params, samples.data(), static_cast<int>(count));
        // Keep the main transcript, and keep the framed stream aligned for the next utterance.
        if (short_reply && (status != 0 || deadline_elapsed(&deadline))) {
            if (!write_reply("")) {
                return 4;
            }
            continue;
        }
        if (status != 0) {
            return 6;
        }
        if (!write_reply(transcript_text(model.get(), voiced_ms, from_ms, until_ms))) {
            return 4;
        }
    }
    return std::cin.eof() ? 0 : 5;
}

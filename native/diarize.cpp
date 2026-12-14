#include <sherpa-onnx/c-api/c-api.h>
#include <cmath>
#include <cstdlib>
#include <fstream>
#include <memory>

template <class T, class D>
static auto owned(const T *p, D destroy) {
    return std::unique_ptr<const T, D>(p, destroy);
}

// Input is the same normalized mono PCM used for ASR and playback.
int main(int argc, char **argv) {
    if (argc != 5 && argc != 6) return 1;
    // The app requests metadata using the environment. Older callers and
    // command-line evaluations still receive the original array format.
    const char *requested = argc == 6 ? argv[5] : std::getenv("MALIMANA_DIARIZATION_THRESHOLD");
    float cluster_threshold = 0.65f;
    if (requested) {
        char *end = nullptr;
        cluster_threshold = std::strtof(requested, &end);
        if (end == requested || *end != '\0' || !std::isfinite(cluster_threshold) ||
            cluster_threshold <= 0.0f || cluster_threshold > 2.0f) return 1;
    }
    auto wave = owned(SherpaOnnxReadWave(argv[3]), SherpaOnnxFreeWave);
    if (!wave || wave->sample_rate != 16000 || wave->num_samples <= 0) return 2;

    SherpaOnnxOfflineSpeakerDiarizationConfig config{};
    config.segmentation.pyannote.model = argv[1];
    config.segmentation.num_threads = 2;
    config.segmentation.provider = "cpu";
    config.embedding.model = argv[2];
    config.embedding.num_threads = 2;
    config.embedding.provider = "cpu";
    config.clustering.num_clusters = -1;
    config.clustering.threshold = cluster_threshold;
    config.min_duration_on = 0.3f;
    config.min_duration_off = 0.5f;
    auto engine = owned(SherpaOnnxCreateOfflineSpeakerDiarization(&config),
                        SherpaOnnxDestroyOfflineSpeakerDiarization);
    if (!engine || SherpaOnnxOfflineSpeakerDiarizationGetSampleRate(engine.get()) != wave->sample_rate) return 3;
    auto result = owned(SherpaOnnxOfflineSpeakerDiarizationProcess(
        engine.get(), wave->samples, wave->num_samples), SherpaOnnxOfflineSpeakerDiarizationDestroyResult);
    if (!result) return 4;
    int count = SherpaOnnxOfflineSpeakerDiarizationResultGetNumSegments(result.get());
    auto spans = owned(SherpaOnnxOfflineSpeakerDiarizationResultSortByStartTime(result.get()),
                       SherpaOnnxOfflineSpeakerDiarizationDestroySegment);
    if (count < 0 || (count && !spans)) return 5;
    std::ofstream output(argv[4]);
    const bool report_profile = argc == 5 && requested;
    if (report_profile) output << "{\"threshold\":" << cluster_threshold << ",\"turns\":";
    output << '[';
    for (int i = 0; i < count; ++i) {
        const auto &span = spans.get()[i];
        if (!std::isfinite(span.start) || !std::isfinite(span.end) ||
            span.start < 0 || span.end <= span.start || span.speaker < 0) return 6;
        if (i) output << ',';
        output << '[' << std::llround(span.start * 1000.0) << ','
               << std::llround(span.end * 1000.0) << ',' << span.speaker << ']';
    }
    output << ']';
    if (report_profile) output << '}';
    output << '\n';
    output.close();
    return output.fail() ? 7 : 0;
}

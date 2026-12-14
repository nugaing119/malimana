cmake_minimum_required(VERSION 3.16)
project(malimana_audio_workers LANGUAGES C CXX)

add_subdirectory("${WHISPER_SOURCE}" whisper)
add_executable(whisper-live main.cpp)
target_compile_features(whisper-live PRIVATE cxx_std_17)
target_link_libraries(whisper-live PRIVATE whisper)

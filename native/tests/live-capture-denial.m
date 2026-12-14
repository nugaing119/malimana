// Exercise the production denial path without changing macOS privacy settings.
// Run with NSZombieEnabled=YES to catch reads after the capture is released.
#import <CoreGraphics/CoreGraphics.h>
#import <CoreFoundation/CoreFoundation.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <assert.h>

static bool deny(void) { return false; }
#define CGPreflightScreenCaptureAccess deny
#define CGRequestScreenCaptureAccess deny
#import "../macos-live-audio.m"

bool malimana_live_input_allowed(uint64_t token) { return true; }

void malimana_live_samples(uint64_t token, int32_t source, const float *samples, size_t count) {
    fprintf(stderr, "captured samples after permission denial\n");
    exit(3);
}

void malimana_live_stopped(uint64_t token, int status) {
    (void)token;
    (void)status;
}

void malimana_live_status(uint64_t token, int status) {
    static uint64_t expected = 42;
    fprintf(stderr, "capture %llu returned status %d\n", token, status);
    if (token != expected || status != 2 || activeCapture != nil) {
        exit(4);
    }
    if (expected == 42) {
        expected++;
        malimana_audio_start(expected, MalimanaSystemAudio);
    } else {
        exit(0);
    }
}

int main(void) {
    @autoreleasepool {
        NSError *denied = [NSError errorWithDomain:SCStreamErrorDomain code:SCStreamErrorUserDeclined userInfo:nil];
        NSError *other = [NSError errorWithDomain:NSCocoaErrorDomain code:SCStreamErrorUserDeclined userInfo:nil];
        assert(screenCaptureStatus(denied, 3) == 2);
        assert(screenCaptureStatus(other, 3) == 3);
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(3 * NSEC_PER_SEC)),
            dispatch_get_main_queue(), ^{ exit(5); });
        malimana_audio_start(42, MalimanaSystemAudio);
        CFRunLoopRun();
    }
    return 6;
}

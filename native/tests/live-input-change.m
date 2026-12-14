// Deliver the same configuration notification as a headset or input change.
// An in-memory engine and node replace the hardware. No microphone is opened.
#import <AVFoundation/AVFoundation.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <assert.h>
#include <stdio.h>

@interface TestInput : NSObject
@property(nonatomic) BOOL tapped;
@end
@implementation TestInput
- (AVAudioFormat *)outputFormatForBus:(AVAudioNodeBus)bus {
    assert(bus == 0);
    return [[AVAudioFormat alloc] initStandardFormatWithSampleRate:48000 channels:1];
}
- (void)installTapOnBus:(AVAudioNodeBus)bus bufferSize:(AVAudioFrameCount)frames
                 format:(AVAudioFormat *)format block:(AVAudioNodeTapBlock)block {
    assert(!self.tapped && bus == 0 && frames && format && block);
    self.tapped = YES;
}
- (void)removeTapOnBus:(AVAudioNodeBus)bus {
    assert(bus == 0 && self.tapped);
    self.tapped = NO;
}
@end

@interface TestEngine : NSObject
@property(nonatomic,readonly) TestInput *inputNode;
@property(nonatomic) BOOL running;
@end
@implementation TestEngine
- (instancetype)init {
    self = [super init];
    if (self) _inputNode = [[TestInput alloc] init];
    return self;
}
- (BOOL)startAndReturnError:(NSError **)error {
    assert(self.inputNode.tapped);
    self.running = YES;
    return YES;
}
- (void)stop { self.running = NO; }
@end

#define AVAudioEngine TestEngine
#define AVAudioInputNode TestInput
#import "../macos-live-audio.m"
#undef AVAudioInputNode
#undef AVAudioEngine

static uint64_t token;
static int opened;
static int changes;
bool malimana_live_input_allowed(uint64_t value) { return value == token; }
void malimana_live_samples(uint64_t value, int32_t source, const float *samples, size_t count) {
    abort();
}
void malimana_live_stopped(uint64_t value, int status) { abort(); }
void malimana_live_status(uint64_t value, int status) {
    assert(value == token);
    if (status == 0) {
        assert(activeCapture != nil);
        opened++;
    } else {
        assert(status == 5 && !activeCapture);
        changes++;
    }
}

static void notify(TestEngine *engine) {
    [NSNotificationCenter.defaultCenter postNotificationName:AVAudioEngineConfigurationChangeNotification object:engine];
}
int main(void) {
    @autoreleasepool {
        TestEngine *old = nil;
        for (int i = 1; i <= 3; i++) {
            token = (uint64_t)i;
            activeCapture = [[MalimanaAudioCapture alloc] init];
            activeCapture.token = token;
            activeCapture.requested = MalimanaMicrophone;
            [activeCapture connectMicrophone];
            TestEngine *current = activeCapture.engine;
            assert(opened == i && current.running && current.inputNode.tapped);
            if (old) notify(old);
            assert(changes == i-1 && current.running);
            notify(current);
            assert(!activeCapture && !current.running && !current.inputNode.tapped);
            notify(current);
            assert(changes == i);
            old = current;
        }
        puts("Three input changes passed. Old device notifications ignored, taps detached.");
    }
}

#import <AVFoundation/AVFoundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreMedia/CoreMedia.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <math.h>

typedef NS_OPTIONS(int32_t, MalimanaAudioSource) {
    MalimanaMicrophone = 1,
    MalimanaSystemAudio = 2,
};

extern bool malimana_live_input_allowed(uint64_t token);
extern void malimana_live_samples(uint64_t token, int32_t source, const float *samples, size_t count);
extern void malimana_live_status(uint64_t token, int status);
extern void malimana_live_stopped(uint64_t token, int status);

int malimana_microphone_status(void) {
    AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
    if (status == AVAuthorizationStatusAuthorized) return 1;
    if (status == AVAuthorizationStatusDenied || status == AVAuthorizationStatusRestricted) return 2;
    return 0;
}

bool malimana_screen_preflight(void) {
    return CGPreflightScreenCaptureAccess();
}

bool malimana_microphone_blocked(void) {
    AVAuthorizationStatus status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
    return status == AVAuthorizationStatusDenied || status == AVAuthorizationStatusRestricted;
}

static int screenCaptureStatus(NSError *error, int fallback) API_AVAILABLE(macos(12.3)) {
    if ([error.domain isEqualToString:SCStreamErrorDomain] && error.code == SCStreamErrorUserDeclined) {
        return 2;
    }
    return fallback;
}

@interface MalimanaAudioCapture : NSObject <SCStreamOutput, SCStreamDelegate>
@property(nonatomic) uint64_t token;
@property(nonatomic) MalimanaAudioSource requested;
@property(nonatomic, strong) AVAudioEngine *engine;
@property(nonatomic, strong) SCStream *stream API_AVAILABLE(macos(12.3));
@property(nonatomic, strong) id inputObserver;
@property(nonatomic) BOOL tapInstalled;
- (void)startMicrophone API_AVAILABLE(macos(10.14));
- (void)startSystemAudio;
- (void)stop;
- (void)stopWithCompletion:(void (^)(int status))completion;
@end

// Ownership and state transitions stay on AppKit's main queue. Audio callbacks
// deliver samples or errors with their original token.
static MalimanaAudioCapture *activeCapture;

@implementation MalimanaAudioCapture

- (void)fail:(int)status {
    if (activeCapture == self) {
        // The global reference can be the last owner of this capture.
        const uint64_t token = self.token;
        [self stop];
        activeCapture = nil;
        malimana_live_status(token, status);
    }
}

- (void)startMicrophone API_AVAILABLE(macos(10.14)) {
    AVAuthorizationStatus permission = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
    if (permission == AVAuthorizationStatusNotDetermined) {
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (activeCapture != self || !malimana_live_input_allowed(self.token)) return;
                if (granted) [self connectMicrophone]; else [self fail:1];
            });
        }];
    } else if (permission == AVAuthorizationStatusAuthorized) {
        [self connectMicrophone];
    } else {
        [self fail:1];
    }
}

- (void)connectMicrophone {
    self.engine = [[AVAudioEngine alloc] init];
    AVAudioInputNode *input = self.engine.inputNode;
    AVAudioFormat *hardware = [input outputFormatForBus:0];
    if (hardware.channelCount == 0 || hardware.sampleRate <= 0) {
        [self fail:3];
        return;
    }
    AVAudioFormat *mono = [[AVAudioFormat alloc] initStandardFormatWithSampleRate:16000 channels:1];
    AVAudioConverter *converter = [[AVAudioConverter alloc] initFromFormat:hardware toFormat:mono];
    if (!converter) {
        [self fail:3];
        return;
    }
    converter.downmix = YES;
    const uint64_t token = self.token;
    const double ratio = mono.sampleRate / hardware.sampleRate;
    __block AVAudioPCMBuffer *output;
    @try {
        [input installTapOnBus:0 bufferSize:1024 format:hardware block:^(AVAudioPCMBuffer *buffer, AVAudioTime *when) {
            (void)when;
            const AVAudioFrameCount capacity = (AVAudioFrameCount)ceil(buffer.frameLength * ratio) + 64;
            if (output.frameCapacity < capacity) {
                output = [[AVAudioPCMBuffer alloc] initWithPCMFormat:mono frameCapacity:capacity];
            }
            if (!output) return;
            output.frameLength = 0;
            __block BOOL supplied = NO;
            NSError *error = nil;
            AVAudioConverterOutputStatus outcome = [converter convertToBuffer:output error:&error withInputFromBlock:^AVAudioBuffer *(AVAudioPacketCount packets, AVAudioConverterInputStatus *status) {
                (void)packets;
                if (supplied) {
                    *status = AVAudioConverterInputStatus_NoDataNow;
                    return nil;
                }
                supplied = YES;
                *status = AVAudioConverterInputStatus_HaveData;
                return buffer;
            }];
            if (outcome == AVAudioConverterOutputStatus_Error || error) {
                malimana_live_status(token, 3);
            } else if (output.frameLength && output.floatChannelData) {
                malimana_live_samples(token, MalimanaMicrophone, output.floatChannelData[0], output.frameLength);
            }
        }];
        self.tapInstalled = YES;
        NSError *error = nil;
        if (![self.engine startAndReturnError:&error]) {
            [self fail:3];
            return;
        }
        __weak MalimanaAudioCapture *weakSelf = self;
        self.inputObserver = [[NSNotificationCenter defaultCenter]
            addObserverForName:AVAudioEngineConfigurationChangeNotification
            object:self.engine queue:[NSOperationQueue mainQueue]
            usingBlock:^(NSNotification *notice) {
                (void)notice;
                [weakSelf fail:5];
            }];
        if (self.requested & MalimanaSystemAudio) {
            [self startSystemAudio];
        } else {
            malimana_live_status(token, 0);
        }
    } @catch (NSException *exception) {
        [self fail:3];
    }
}

- (void)startSystemAudio {
    if (@available(macOS 13.0, *)) {
        if (!CGPreflightScreenCaptureAccess() && !CGRequestScreenCaptureAccess()) {
            [self fail:2];
            return;
        }
        [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
            completionHandler:^(SCShareableContent *content, NSError *error) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    if (activeCapture != self || !malimana_live_input_allowed(self.token)) return;
                    if (error || !content.displays.firstObject) {
                        [self fail:screenCaptureStatus(error, 3)];
                        return;
                    }
                    [self connectSystemAudio:content.displays.firstObject];
                });
            }];
    } else {
        [self fail:4];
    }
}

- (void)connectSystemAudio:(SCDisplay *)display API_AVAILABLE(macos(13.0)) {
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDisplay:display
        excludingApplications:@[] exceptingWindows:@[]];
    SCStreamConfiguration *configuration = [[SCStreamConfiguration alloc] init];
    configuration.capturesAudio = YES;
    configuration.excludesCurrentProcessAudio = YES;
    configuration.sampleRate = 16000;
    configuration.channelCount = 1;
    configuration.width = 64;
    configuration.height = 64;
    configuration.minimumFrameInterval = CMTimeMake(1, 2);
    self.stream = [[SCStream alloc] initWithFilter:filter configuration:configuration delegate:self];
    dispatch_queue_t audioQueue = dispatch_queue_create("app.malimana.live.system", DISPATCH_QUEUE_SERIAL);
    NSError *error = nil;
    if (![self.stream addStreamOutput:self type:SCStreamOutputTypeAudio sampleHandlerQueue:audioQueue error:&error]) {
        [self fail:screenCaptureStatus(error, 3)];
        return;
    }
    SCStream *stream = self.stream;
    [stream startCaptureWithCompletionHandler:^(NSError *failure) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (activeCapture != self || !malimana_live_input_allowed(self.token)) {
                if (!failure) [stream stopCaptureWithCompletionHandler:nil];
                return;
            }
            if (failure) [self fail:screenCaptureStatus(failure, 3)];
            else malimana_live_status(self.token, 0);
        });
    }];
}

- (void)stream:(SCStream *)stream didStopWithError:(NSError *)error API_AVAILABLE(macos(12.3)) {
    dispatch_async(dispatch_get_main_queue(), ^{ [self fail:screenCaptureStatus(error, 5)]; });
}

- (void)stream:(SCStream *)stream didOutputSampleBuffer:(CMSampleBufferRef)buffer ofType:(SCStreamOutputType)type API_AVAILABLE(macos(12.3)) {
    if (@available(macOS 13.0, *)) {
        if (type != SCStreamOutputTypeAudio || !CMSampleBufferDataIsReady(buffer)) return;
        CMFormatDescriptionRef description = CMSampleBufferGetFormatDescription(buffer);
        const AudioStreamBasicDescription *format = description
            ? CMAudioFormatDescriptionGetStreamBasicDescription(description) : NULL;
        if (!format || format->mChannelsPerFrame != 1 || format->mSampleRate != 16000 ||
            format->mFormatID != kAudioFormatLinearPCM || format->mBitsPerChannel != 32 ||
            !(format->mFormatFlags & kAudioFormatFlagIsFloat)) {
            dispatch_async(dispatch_get_main_queue(), ^{ [self fail:3]; });
            return;
        }
        AudioBufferList audio;
        CMBlockBufferRef storage = NULL;
        OSStatus status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(buffer, NULL,
            &audio, sizeof(audio), NULL, NULL,
            kCMSampleBufferFlag_AudioBufferList_Assure16ByteAlignment, &storage);
        if (status == noErr && audio.mNumberBuffers == 1 && audio.mBuffers[0].mData) {
            malimana_live_samples(self.token, MalimanaSystemAudio, audio.mBuffers[0].mData,
                audio.mBuffers[0].mDataByteSize / sizeof(float));
        }
        if (storage) CFRelease(storage);
    }
}

- (void)stop {
    [self stopWithCompletion:nil];
}

- (void)stopWithCompletion:(void (^)(int status))completion {
    if (self.inputObserver) {
        [[NSNotificationCenter defaultCenter] removeObserver:self.inputObserver];
        self.inputObserver = nil;
    }
    [self.engine stop];
    if (self.tapInstalled) {
        [self.engine.inputNode removeTapOnBus:0];
        self.tapInstalled = NO;
    }
    self.engine = nil;
    if (@available(macOS 12.3, *)) {
        SCStream *stream = self.stream;
        self.stream = nil;
        if (stream) {
            [stream stopCaptureWithCompletionHandler:^(NSError *failure) {
                if (completion) completion(failure ? 5 : 0);
            }];
            return;
        }
    }
    if (completion) completion(0);
}
@end

void malimana_audio_start(uint64_t token, int32_t sources) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!malimana_live_input_allowed(token)) return;
        if (activeCapture) {
            malimana_live_status(token, 3);
            return;
        }
        activeCapture = [[MalimanaAudioCapture alloc] init];
        activeCapture.token = token;
        activeCapture.requested = (MalimanaAudioSource)sources;
        if (!(sources & MalimanaMicrophone)) {
            [activeCapture startSystemAudio];
        } else if (@available(macOS 10.14, *)) {
            [activeCapture startMicrophone];
        } else {
            [activeCapture fail:3];
        }
    });
}
void malimana_audio_stop(uint64_t token) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (activeCapture.token == token) {
            MalimanaAudioCapture *capture = activeCapture;
            activeCapture = nil;
            [capture stopWithCompletion:^(int status) {
                malimana_live_stopped(token, status);
            }];
        } else {
            malimana_live_stopped(token, 0);
        }
    });
}

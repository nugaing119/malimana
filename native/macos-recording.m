#import <AudioToolbox/AudioToolbox.h>
#import <Foundation/Foundation.h>

// Called on one dedicated writer thread. The destination is inside a private,
// newly created directory. Never erase a file at a user-supplied path.
ExtAudioFileRef malimana_m4a_open(const char *path) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        AudioStreamBasicDescription format = {
            .mSampleRate = 16000, .mFormatID = kAudioFormatMPEG4AAC, .mChannelsPerFrame = 1,
        };
        UInt32 size = sizeof(format);
        if (AudioFormatGetProperty(kAudioFormatProperty_FormatInfo, 0, NULL, &size, &format)) return NULL;
        ExtAudioFileRef file = NULL;
        if (ExtAudioFileCreateWithURL((__bridge CFURLRef)url, kAudioFileM4AType, &format,
                                      NULL, 0, &file)) return NULL;
        AudioStreamBasicDescription pcm = {
            .mSampleRate = 16000, .mFormatID = kAudioFormatLinearPCM,
            .mFormatFlags = kAudioFormatFlagsNativeFloatPacked,
            .mBytesPerPacket = 4, .mFramesPerPacket = 1, .mBytesPerFrame = 4,
            .mChannelsPerFrame = 1, .mBitsPerChannel = 32,
        };
        if (ExtAudioFileSetProperty(file, kExtAudioFileProperty_ClientDataFormat, sizeof(pcm), &pcm)) {
            ExtAudioFileDispose(file);
            return NULL;
        }
        return file;
    }
}

OSStatus malimana_m4a_write(ExtAudioFileRef file, const float *pcm, UInt32 count) {
    @autoreleasepool {
        AudioBufferList data = {
            .mNumberBuffers = 1,
            .mBuffers = {{1, count * (UInt32)sizeof(float), (void *)pcm}},
        };
        return ExtAudioFileWrite(file, count, &data);
    }
}

OSStatus malimana_m4a_close(ExtAudioFileRef file) {
    @autoreleasepool {
        return ExtAudioFileDispose(file);
    }
}

// Build for macOS 14+ with -fobjc-arc -framework AppKit -framework ScreenCaptureKit.
// Capture only the two owned test windows. No desktop or third-party window is included.
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#import "../macos-captions.m"
#include <assert.h>

static NSWindow *meeting;
static BOOL hidden;
static void finish(BOOL success, NSString *message) {
    fprintf(stderr, "%s\n",message.UTF8String);
    exit(success ? 0 : 1);
}

void malimana_caption_panel_action(uint32_t id, uint8_t action) {
    assert(id == 52 && action == 6);
    hidden = YES;
}

static void afterUpdates(void (^block)(void)) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 350 * NSEC_PER_MSEC), dispatch_get_main_queue(), block);
}

static NSDictionary *caption(NSInteger n, NSString *ko, NSString *en) {
    return @{@"sequence":@(n), @"finalized":@YES, @"original":ko, @"translation":en,
             @"source":@"시스템 소리"};
}

// Count the pixels of the solid green test window, which the dark overlay obscures.
static size_t greenPixels(CGImageRef image) {
    size_t width = CGImageGetWidth(image), height = CGImageGetHeight(image);
    CGColorSpaceRef space = CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx = CGBitmapContextCreate(NULL,width,height,8,width*4,space,
        kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(space);
    assert(ctx);
    CGContextDrawImage(ctx,CGRectMake(0,0,width,height),image);
    uint8_t *bytes = CGBitmapContextGetData(ctx);
    size_t green = 0;
    for (size_t i = 0; i < width*height*4; i+=4) {
        if (bytes[i+1] > 195 && bytes[i] < 125 && bytes[i+2] < 125) ++green;
    }
    CGContextRelease(ctx);
    return green;
}

static void capture(SCContentFilter *filter, void (^next)(size_t)) {
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    config.showsCursor = NO;
    config.width = NSWidth(filter.contentRect);
    config.height = NSHeight(filter.contentRect);
    [SCScreenshotManager captureImageWithFilter:filter configuration:config completionHandler:^(CGImageRef image, NSError *error) {
        if (error || !image) finish(NO, error.localizedDescription ?: @"Missing test image");
        size_t green = greenPixels(image);
        dispatch_async(dispatch_get_main_queue(), ^{ next(green); });
    }];
}

static void verify(SCDisplay *display, SCWindow *base, SCWindow *panel) {
    SCContentFilter *onlyMeeting = [[SCContentFilter alloc] initWithDisplay:display includingWindows:@[base]];
    SCContentFilter *group = [[SCContentFilter alloc] initWithDisplay:display includingWindows:@[base,panel]];
    capture(onlyMeeting, ^(size_t reference) {
        capture(group, ^(size_t visible) {
            [captionPanel hideForSharing:nil];
            assert(hidden && !captionPanel.visible);
            afterUpdates(^{
                capture(group, ^(size_t protectedPixels) {
                    NSLog(@"Test window visible pixels: single %zu, with overlay %zu, after hide %zu",
                          reference,visible,protectedPixels);
                    BOOL passed = reference > 10000 && visible < reference*0.80 && protectedPixels > reference*0.98;
                    finish(passed, passed ? @"ScreenCaptureKit sharing checks passed" : @"Unexpected window coverage");
                });
            });
        });
    });
}

// Produce a preview only when explicitly requested by the test runner.
static void previewThenVerify(SCDisplay *display, SCWindow *base, SCWindow *panel) {
    NSString *path = NSProcessInfo.processInfo.environment[@"MALIMANA_TEST_PREVIEW"];
    if (!path.length) { verify(display,base,panel); return; }
    SCContentFilter *filter = [[SCContentFilter alloc] initWithDesktopIndependentWindow:panel];
    SCStreamConfiguration *config = [SCStreamConfiguration new];
    config.showsCursor = NO;
    config.ignoreShadowsSingleWindow = YES;
    config.width = panel.frame.size.width*2;
    config.height = panel.frame.size.height*2;
    [SCScreenshotManager captureImageWithFilter:filter configuration:config completionHandler:^(CGImageRef image, NSError *error) {
        if (error || !image) finish(NO, @"Could not capture test panel");
        NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithCGImage:image];
        NSData *png = [bitmap representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
        if (![png writeToFile:path atomically:YES]) finish(NO,@"Could not write test preview");
        dispatch_async(dispatch_get_main_queue(), ^{ verify(display,base,panel); });
    }];
}

static void inspectWindows(void) {
    CGWindowID meetingID = meeting.windowNumber, panelID = captionPanel.windowNumber;
    CGDirectDisplayID screen = [meeting.screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
    [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES
        completionHandler:^(SCShareableContent *content, NSError *error) {
            if (error) finish(NO, error.localizedDescription);
            SCWindow *base = nil, *panel = nil;
            SCDisplay *display = nil;
            for (SCWindow *w in content.windows) {
                if (w.owningApplication.processID != NSProcessInfo.processInfo.processIdentifier) continue;
                if (w.windowID == meetingID) base = w;
                if (w.windowID == panelID) panel = w;
            }
            for (SCDisplay *d in content.displays) if (d.displayID == screen) display = d;
            if (!base || !panel || !display) finish(NO, @"Cannot find both test windows");
            dispatch_async(dispatch_get_main_queue(), ^{ previewThenVerify(display,base,panel); });
        }];
}

int main(void) {
    @autoreleasepool {
        assert(getenv("CFFIXED_USER_HOME"));
        [NSApplication sharedApplication];
        if (!CGPreflightScreenCaptureAccess()) finish(NO, @"No existing screen recording permission.");
        NSRect screen = NSScreen.mainScreen.visibleFrame;
        NSRect box = NSMakeRect(NSMidX(screen)-360,NSMidY(screen)-190,720,380);
        meeting = [[NSWindow alloc] initWithContentRect:box styleMask:NSWindowStyleMaskBorderless
                                                backing:NSBackingStoreBuffered defer:NO];
        meeting.backgroundColor = NSColor.greenColor;
        meeting.hasShadow = NO;
        [meeting orderFrontRegardless];
        [NSUserDefaults.standardUserDefaults setInteger:3 forKey:@"captionOverlayRecentCount"];
        NSDictionary *frame = @{@"sessionGeneration":@1,@"bilingual":@YES,@"phase":@"capturing",@"status":@"듣는 중",
            @"previous":@[caption(1,@"새 버전 시험이 끝났습니다.",@"We finished testing the new version."),
                          caption(2,@"금요일에 결과를 공유하겠습니다.",@"I’ll share the results on Friday.")],
            @"caption":caption(3,@"다음 회의는 오후 세 시입니다.",@"Our next meeting is at three.")};
        NSData *data = [NSJSONSerialization dataWithJSONObject:frame options:0 error:NULL];
        malimana_caption_panel_render(52,data.bytes,data.length,true,false);
        [captionPanel setFrame:NSInsetRect(box,30,35) display:YES];
        afterUpdates(^{ inspectWindows(); });
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW,15*NSEC_PER_SEC),dispatch_get_main_queue(),^{
            finish(NO,@"Capture test timed out");
        });
        [NSApp run];
    }
}

// Build with clang -fobjc-arc -framework AppKit native/tests/caption-view.m.
// Run under a temporary CFFIXED_USER_HOME so the test only edits its own preferences.
#import "../macos-captions.m"
#include <assert.h>

static uint8_t action;
void malimana_caption_panel_action(uint32_t id, uint8_t code) {
    assert(id == 70);
    action = code;
}

static NSMenu *options(void) {
    NSStackView *actions = (NSStackView *)captionPanel.pauseButton.superview;
    for (NSView *control in actions.arrangedSubviews)
        if ([control isKindOfClass:NSPopUpButton.class]) return ((NSPopUpButton *)control).menu;
    abort();
}

static void choose(NSString *title, NSInteger tag) {
    NSMenu *submenu = [options() itemWithTitle:title].submenu;
    assert(submenu && [submenu indexOfItemWithTag:tag] >= 0);
    [submenu performActionForItemAtIndex:[submenu indexOfItemWithTag:tag]];
}

static void click(NSString *title) {
    NSInteger index = [options() indexOfItemWithTitle:title];
    assert(index >= 0);
    [options() performActionForItemAtIndex:index];
}

static NSDictionary *line(int sequence) {
    return @{@"sequence": @(sequence), @"original": [NSString stringWithFormat:@"원문 %d",sequence],
        @"translation": [NSString stringWithFormat:@"Line %d", sequence], @"finalized": @YES};
}

static void render(BOOL show) {
    NSDictionary *frame = @{@"sessionGeneration": @2, @"phase": @"capturing", @"status": @"듣는 중",
        @"bilingual": @YES, @"caption": line(5), @"previous": @[line(1),line(2),line(3),line(4)]};
    NSData *data = [NSJSONSerialization dataWithJSONObject:frame options:0 error:NULL];
    malimana_caption_panel_render(70, data.bytes, data.length, show, false);
}

static void expectSize(NSString *word, CGFloat size) {
    NSTextStorage *text = captionPanel.captionView.textStorage;
    NSUInteger i = [text.string rangeOfString:word].location;
    assert(i != NSNotFound);
    NSFont *font = [text attribute:NSFontAttributeName atIndex:i effectiveRange:NULL];
    assert(font.pointSize == size);
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        assert(getenv("CFFIXED_USER_HOME"));
        [NSApplication sharedApplication];
        // Only this dedicated test executable owns these defaults.
        assert(!NSBundle.mainBundle.bundleIdentifier);
        NSUserDefaults *prefs = NSUserDefaults.standardUserDefaults;
        if (argc == 2 && strcmp(argv[1], "--restore") == 0) {
            render(YES);
            assert([captionPanel.captionView.string hasPrefix:@"Line 1"]);
            expectSize(@"Line 5",30);
            expectSize(@"원문 5",20);
            assert(fabs(captionPanel.backgroundColor.alphaComponent - 0.6) < 0.001);
            assert(NSEqualRects(captionPanel.frame,NSMakeRect(90,100,630,320)));
            malimana_caption_panel_hide();
            puts("restored overlay preferences across launches");
            return 0;
        }
        for (NSString *key in @[@"captionOverlayOriginalSize", @"captionOverlayTranslatedSize",
             @"captionOverlayRecentCount", @"captionOverlayOpacity", @"captionOverlayFontOffset",
             @"captionOverlayFrame"]) [prefs removeObjectForKey:key];
        render(YES);
        assert([captionPanel.captionView.string isEqualToString:@"Line 5\n원문 5"]);
        click(@"기본 크기");
        CGFloat base = NSWidth(captionPanel.frame);
        click(@"화면 상단");
        CGFloat upper = NSMinY(captionPanel.frame);
        click(@"화면 하단");
        assert(NSMinY(captionPanel.frame) < upper);
        click(@"넓게 보기");
        assert(NSWidth(captionPanel.frame) >= base);
        choose(@"배경 불투명도", 60);
        assert(fabs(captionPanel.backgroundColor.alphaComponent - 0.6) < 0.001);
        assert(!captionPanel.opaque && captionPanel.alphaValue == 1);
        choose(@"번역문 크기", 30);
        expectSize(@"Line 5",30);
        expectSize(@"원문 5",14);
        choose(@"원문 크기", 12);
        [captionPanel displayFrame:@{@"sessionGeneration":@3, @"bilingual":@YES, @"phase":@"capturing",
            @"caption":@{@"sequence":@1, @"original":@"임시 원문", @"finalized":@YES}}];
        expectSize(@"임시 원문",12);
        render(YES);
        choose(@"원문 크기", 20);
        expectSize(@"Line 5",30);
        expectSize(@"원문 5",20);
        for (NSInteger count = 1; count <= 5; ++count) {
            choose(@"최근 발언", count);
            NSString *text = captionPanel.captionView.string;
            assert([text componentsSeparatedByString:@"Line "].count == count + 1);
            assert(([text hasPrefix:[NSString stringWithFormat:@"Line %ld",6L-count]]));
            assert([text hasSuffix:@"원문 5"]);
        }
        NSDictionary *both = @{@"sessionGeneration":@4,@"bilingual":@YES,@"phase":@"capturing",
            @"previous":@[@{@"sequence":@1,@"source":@"마이크",@"original":@"첫 문장",@"translation":@"First",@"finalized":@YES}],
            @"caption":@{@"sequence":@2,@"source":@"시스템 소리",@"original":@"두 번째",@"translation":@"Second",@"finalized":@YES}};
        [captionPanel displayFrame:both];
        assert([captionPanel.captionView.string containsString:@"마이크"]);
        assert([captionPanel.captionView.string containsString:@"시스템 소리"]);
        render(YES);
        [captionPanel.originalButton performClick:nil];
        assert(![captionPanel.captionView.string containsString:@"원문"]);
        [captionPanel.originalButton performClick:nil];
        click(@"마우스 통과");
        assert(captionPanel.ignoresMouseEvents && action == 4);
        malimana_caption_panel_mouse(99);
        assert(captionPanel.ignoresMouseEvents);
        malimana_caption_panel_mouse(70);
        assert(!captionPanel.ignoresMouseEvents && action == 5);
        click(@"마우스 통과");
        assert(captionPanel.ignoresMouseEvents && action == 4);
        malimana_caption_panel_hide();
        render(YES);
        assert(!captionPanel.ignoresMouseEvents);
        [captionPanel setFrame:NSMakeRect(90,100,630,320) display:YES];
        NSRect saved = captionPanel.frame;
        malimana_caption_panel_hide();
        captionPanel = nil;
        render(YES);
        assert(NSEqualRects(captionPanel.frame,saved));
        assert([captionPanel.captionView.string hasPrefix:@"Line 1"]);
        expectSize(@"Line 5",30);
        expectSize(@"원문 5",20);
        assert(fabs(captionPanel.backgroundColor.alphaComponent - 0.6) < 0.001);
        click(@"화면 공유 전 작은 창 숨기기");
        assert(action == 6 && !captionPanel.visible && !captionPanel.captionView.string.length);
        render(NO);
        assert(!captionPanel.visible && !captionPanel.captionView.string.length);
        [NSUserDefaults.standardUserDefaults setObject:@"{{80000,80000},{720,360}}" forKey:@"captionOverlayFrame"];
        captionPanel = nil;
        render(YES);
        assert(NSContainsRect(captionPanel.screen.visibleFrame, captionPanel.frame));
        assert(NSEqualSizes(captionPanel.frame.size,NSMakeSize(720,360)));
        malimana_caption_panel_hide();
        [prefs setObject:NSStringFromRect(saved) forKey:@"captionOverlayFrame"];
        [prefs synchronize];
        puts("overlay options, history, frame restoration and sharing hide passed");
    }
}

#include <assert.h>
#import "../macos-captions.m"

static uint8_t lastAction = UINT8_MAX;

void malimana_caption_panel_action(uint32_t id, uint8_t action) {
    assert(id == 41);
    lastAction = action;
}

static void sendFrame(NSUInteger generation, NSString *phase, BOOL bilingual, NSUInteger sequence,
                      BOOL finalized, NSString *original, NSString *translation, NSString *error) {
    NSDictionary *caption = @{@"sequence": @(sequence), @"finalized": @(finalized), @"original": original,
                              @"translation": translation, @"translationError": error};
    NSDictionary *frame = @{@"sessionGeneration": @(generation), @"phase": phase, @"status": @"시험",
                            @"bilingual": @(bilingual), @"caption": caption};
    NSData *data = [NSJSONSerialization dataWithJSONObject:frame options:0 error:NULL];
    malimana_caption_panel_render(41, data.bytes, data.length, false, false);
}

static void expectText(NSString *text) {
    assert([captionPanel.captionView.string isEqualToString:text]);
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        // Exercise the production frame and timer paths without putting a window on screen.
        captionPanel = makeCaptionPanel();
        captionPanel.controlID = 41;
        [captionPanel setContentSize:captionPanel.contentMinSize];
        [captionPanel.contentView layoutSubtreeIfNeeded];

        sendFrame(1, @"capturing", YES, 1, YES, @"첫 문장", @"First sentence", @"");
        NSTimeInterval firstShown = NSProcessInfo.processInfo.systemUptime;
        NSFont *translationFont = [captionPanel.captionView.textStorage attribute:NSFontAttributeName atIndex:0 effectiveRange:NULL];
        NSFont *originalFont = [captionPanel.captionView.textStorage attribute:NSFontAttributeName atIndex:captionPanel.captionView.string.length - 1 effectiveRange:NULL];
        assert(translationFont.pointSize > originalFont.pointSize);
        NSStackView *actions = (NSStackView *)captionPanel.pauseButton.superview;
        NSPopUpButton *options = nil;
        for (NSView *control in actions.arrangedSubviews) {
            if ([control isKindOfClass:NSPopUpButton.class]) options = (NSPopUpButton *)control;
        }
        assert(options);
        NSMenuItem *pin = [options.menu itemWithTitle:@"항상 위에 표시"];
        NSWindowLevel before = captionPanel.level;
        [options.menu performActionForItemAtIndex:[options.menu indexOfItem:pin]];
        assert(captionPanel.level != before);
        [options.menu performActionForItemAtIndex:[options.menu indexOfItem:pin]];
        assert(captionPanel.level == before);
        NSMenu *sizes = [options.menu itemWithTitle:@"글자 크기"].submenu;
        NSInteger previous = [sizes indexOfItemWithTag:captionPanel.fontSizeOffset];
        [sizes performActionForItemAtIndex:[sizes indexOfItemWithTag:6]];
        assert([(NSFont *)[captionPanel.captionView.textStorage attribute:NSFontAttributeName atIndex:0 effectiveRange:NULL] pointSize] == 26);
        [sizes performActionForItemAtIndex:previous];
        expectText(@"First sentence\n첫 문장");
        assert(NSMaxX(captionPanel.originalButton.frame) <= NSMinX(captionPanel.pauseButton.frame));
        assert(NSMaxX(captionPanel.pauseButton.frame) <= NSMinX(captionPanel.stopButton.frame));
        [captionPanel.pauseButton performClick:nil];
        assert(lastAction == 0);
        sendFrame(1, @"capturing", YES, 2, YES, @"둘째 문장", @"", @"번역을 완료하지 못했습니다.");
        expectText(@"First sentence\n첫 문장");
        sendFrame(1, @"paused", YES, 3, YES, @"셋째 문장", @"Third sentence", @"");
        expectText(@"First sentence\n첫 문장");
        assert([captionPanel.pauseButton.title isEqualToString:@"재개"]);
        [captionPanel.pauseButton performClick:nil];
        assert(lastAction == 1);
        [captionPanel.stopButton performClick:nil];
        assert(lastAction == 2);
        NSDate *limit = [NSDate dateWithTimeIntervalSinceNow:3.5];
        while ([captionPanel.captionView.string hasPrefix:@"First sentence"] && limit.timeIntervalSinceNow > 0) {
            [NSRunLoop.mainRunLoop runMode:NSDefaultRunLoopMode beforeDate:limit];
        }
        expectText(@"Third sentence\n셋째 문장");
        assert(NSProcessInfo.processInfo.systemUptime - firstShown >= 2.49);

        sendFrame(2, @"capturing", NO, 1, NO, @"한국어 초안", @"", @"");
        sendFrame(2, @"capturing", NO, 1, YES, @"한국어 확정", @"", @"");
        sendFrame(2, @"capturing", NO, 2, NO, @"다음 초안", @"", @"");
        expectText(@"한국어 확정");

        sendFrame(3, @"capturing", YES, 1, YES, @"원문만 있습니다.", @"", @"번역을 완료하지 못했습니다.");
        sendFrame(3, @"capturing", YES, 2, YES, @"다음 원문", @"Next sentence", @"");
        expectText(@"번역을 완료하지 못했습니다.\n원문만 있습니다.");
        [captionPanel.originalButton performClick:nil];
        expectText(@"Next sentence");

        // A previously read translation may return after a preview disappears.
        captionPanel.readingUntil = 0;
        sendFrame(3, @"capturing", YES, 3, NO, @"미리보기", @"Preview", @"");
        sendFrame(3, @"capturing", YES, 2, YES, @"다음 원문", @"Next sentence", @"");
        sendFrame(3, @"capturing", YES, 3, YES, @"새 문장", @"New sentence", @"");
        expectText(@"New sentence");

        sendFrame(3, @"capturing", YES, 4, YES, @"닫기 전 문장", @"Pending sentence", @"");
        malimana_caption_panel_hide();
        expectText(@"");
        assert(!captionPanel.pendingFrame && !captionPanel.readingTimer);

        NSString *longCaption = [@"공개 기술 자료의 시험 자막을 여러 줄로 표시합니다. " stringByPaddingToLength:600
            withString:@"공개 기술 자료의 시험 자막을 여러 줄로 표시합니다. " startingAtIndex:0];
        sendFrame(4, @"capturing", YES, 1, YES, @"원문", longCaption, @"");
        NSTextView *reader = captionPanel.captionView;
        [reader.layoutManager ensureLayoutForTextContainer:reader.textContainer];
        NSRect textBounds = [reader.layoutManager usedRectForTextContainer:reader.textContainer];
        assert(NSWidth(textBounds) <= reader.textContainer.containerSize.width + 1);
        assert(NSHeight(textBounds) > reader.enclosingScrollView.contentSize.height);
        malimana_caption_panel_hide();
    }
}

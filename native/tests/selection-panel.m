#import <AppKit/AppKit.h>
#include <assert.h>

// Keep copy verification on a fixture pasteboard.
static NSString *copiedText;
@interface FixturePasteboard : NSObject
+ (instancetype)generalPasteboard;
- (NSInteger)clearContents;
- (BOOL)setString:(NSString *)string forType:(NSPasteboardType)type;
@end
@implementation FixturePasteboard
+ (instancetype)generalPasteboard { return [[self alloc] init]; }
- (NSInteger)clearContents { copiedText = nil; return 0; }
- (BOOL)setString:(NSString *)string forType:(NSPasteboardType)type {
    assert([type isEqualToString:NSPasteboardTypeString]);
    copiedText = [string copy];
    return YES;
}
@end

#define NSPasteboard FixturePasteboard
#import "../macos-selection.m"
#undef NSPasteboard

void malimana_selection_request(uint64_t generation, const char *text, size_t length, bool translateKorean) {
    (void)generation;
    (void)text;
    (void)length;
    (void)translateKorean;
    assert(false);
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        MalimanaSelectionPanel *panel = makeSelectionPanel();
        NSString *original = @"  기술 문서의 원문입니다.  ";
        [panel displayMessage:original state:SelectionOriginal];
        [panel.contentView layoutSubtreeIfNeeded];
        assert([panel.heading.stringValue isEqualToString:@"선택한 원문"]);
        assert([panel.textCopyButton.title isEqualToString:@"원문 복사"]);
        assert(panel.englishButton.enabled && !panel.englishButton.hidden);
        CGFloat copyLeft = NSMinX([panel.textCopyButton convertRect:panel.textCopyButton.bounds toView:panel.contentView]);
        CGFloat englishLeft = NSMinX([panel.englishButton convertRect:panel.englishButton.bounds toView:panel.contentView]);
        assert(copyLeft < englishLeft);
        [panel.textCopyButton performClick:nil];
        assert([copiedText isEqualToString:original]);
        assert([panel.textCopyButton.title isEqualToString:@"복사됨"]);

        [panel displayMessage:original state:SelectionOriginalCopyOnly];
        assert(panel.textCopyButton.enabled && !panel.englishButton.enabled);
        [panel displayMessage:@"선택한 텍스트를 OpenAI로 전송합니다." state:SelectionLoading];
        assert(panel.textCopyButton.hidden && panel.englishButton.hidden);
        assert([panel.heading.stringValue isEqualToString:@"선택 번역"]);
        assert([panel.displayedText.string hasSuffix:@"OpenAI로 전송합니다."]);
        [panel displayMessage:@"시험 번역 오류" state:SelectionError];
        assert(panel.textCopyButton.hidden && [panel.heading.stringValue isEqualToString:@"번역 오류"]);

        NSString *result = @"한국어로 표시한 시험 번역입니다.";
        [panel displayMessage:result state:SelectionResult];
        [panel.contentView layoutSubtreeIfNeeded];
        assert([panel.heading.stringValue isEqualToString:@"번역 결과"]);
        assert([panel.textCopyButton.title isEqualToString:@"결과 복사"]);
        assert(panel.textCopyButton.enabled && panel.englishButton.hidden);
        assert(NSMinX([panel.textCopyButton convertRect:panel.textCopyButton.bounds toView:panel.contentView]) == copyLeft);
        [panel.textCopyButton performClick:nil];
        assert([copiedText isEqualToString:result]);
    }
}

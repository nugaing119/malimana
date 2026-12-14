#import <AppKit/AppKit.h>
#include <stdint.h>

void malimana_caption_panel_hide(void);
extern void malimana_caption_panel_action(uint32_t id, uint8_t action);

static const NSTimeInterval captionReadingTime = 2.5;

static NSColor *captionSecondaryInk(void) {
    return [NSColor colorWithSRGBRed:0.81 green:0.85 blue:0.91 alpha:1];
}

static NSColor *captionPrimaryInk(void) {
    return [NSColor colorWithSRGBRed:0.91 green:0.96 blue:1 alpha:1];
}

@interface MalimanaCaptionPanel : NSPanel <NSWindowDelegate>
@property(nonatomic) uint32_t controlID;
@property(nonatomic, strong) NSTextField *statusField;
@property(nonatomic, strong) NSTextView *captionView;
@property(nonatomic, strong) NSButton *originalButton;
@property(nonatomic, strong) NSButton *pauseButton;
@property(nonatomic, strong) NSButton *stopButton;
@property(nonatomic) NSInteger fontSizeOffset;
@property(nonatomic) NSInteger originalSize;
@property(nonatomic) NSInteger translatedSize;
@property(nonatomic) NSInteger singleLanguageSize;
@property(nonatomic) NSInteger recentCount;
@property(nonatomic) BOOL sharingHidden;
@property(nonatomic, strong) NSMenuItem *mouseItem;
@property(nonatomic, strong) NSMenu *options;
- (void)toggleMouse:(id)sender;
- (void)savePosition;
@property(nonatomic, copy) NSDictionary *frameData;
@property(nonatomic, copy) NSDictionary *pendingFrame;
@property(nonatomic, strong) NSTimer *readingTimer;
@property(nonatomic, strong) NSNumber *lastReadSequence;
@property(nonatomic) NSTimeInterval readingUntil;
- (void)displayFrame:(NSDictionary *)frame;
- (void)clearCaption;
@end

static MalimanaCaptionPanel *captionPanel;

static NSString *frameString(NSDictionary *frame, NSString *key) {
    id value = frame[key];
    return [value isKindOfClass:NSString.class] ? value : @"";
}

static NSDictionary *frameCaption(NSDictionary *frame) {
    id caption = frame[@"caption"];
    return [caption isKindOfClass:NSDictionary.class] ? caption : nil;
}

static NSString *readableText(NSDictionary *caption, BOOL bilingual, BOOL showOriginal) {
    if (![caption[@"finalized"] boolValue]) return @"";
    NSString *translation = frameString(caption, @"translation");
    if (bilingual && translation.length) return translation;
    return !bilingual || showOriginal ? frameString(caption, @"original") : @"";
}

static void applyBackground(MalimanaCaptionPanel *panel, NSInteger percent) {
    panel.opaque = percent == 100;
    panel.backgroundColor = [NSColor colorWithSRGBRed:0.125 green:0.169 blue:0.267 alpha:percent / 100.0];
    [panel invalidateShadow];
}

static void checkChoice(NSMenu *menu, NSInteger tag) {
    for (NSMenuItem *item in menu.itemArray) {
        item.state = item.tag == tag ? NSControlStateValueOn : NSControlStateValueOff;
    }
}

static NSInteger savedChoice(NSString *key, NSArray<NSNumber *> *values, NSInteger fallback) {
    NSInteger saved = [NSUserDefaults.standardUserDefaults integerForKey:key];
    return [values containsObject:@(saved)] ? saved : fallback;
}

static void addChoices(MalimanaCaptionPanel *panel, NSString *title, NSString *key,
                       NSArray<NSNumber *> *values, NSString *unit, NSInteger selected) {
    NSMenuItem *parent = [panel.options addItemWithTitle:title action:nil keyEquivalent:@""];
    parent.submenu = [[NSMenu alloc] initWithTitle:title];
    for (NSNumber *value in values) {
        NSString *label = [value.stringValue stringByAppendingString:unit];
        NSMenuItem *item = [parent.submenu addItemWithTitle:label action:@selector(selectChoice:) keyEquivalent:@""];
        item.target = panel;
        item.representedObject = key;
        item.tag = value.integerValue;
    }
    checkChoice(parent.submenu, selected);
}

static NSAttributedString *captionText(NSDictionary *caption, BOOL bilingual, BOOL showOriginal,
                                       NSInteger originalSize, NSInteger translatedSize, BOOL older) {
    NSString *original = frameString(caption, @"original");
    NSString *translationError = frameString(caption, @"translationError");
    NSString *primary = bilingual ? frameString(caption, @"translation") : original;
    BOOL hasPrimary = primary.length > 0;
    BOOL hasOriginal = showOriginal && original.length > 0;
    if (!hasPrimary) {
        if (!caption) {
            primary = @"표시할 자막이 없습니다.";
        } else if (translationError.length) {
            primary = translationError;
        } else {
            primary = @"번역 대기 중…";
        }
    }
    NSMutableParagraphStyle *paragraph = [[NSMutableParagraphStyle alloc] init];
    paragraph.lineSpacing = 2;
    paragraph.lineBreakStrategy = NSLineBreakStrategyHangulWordPriority;
    paragraph.paragraphSpacing = hasOriginal ? 4 : older ? 12 : 0;
    NSDictionary *primaryAttributes = @{
        NSFontAttributeName: [NSFont systemFontOfSize:hasPrimary ? (bilingual ? translatedSize : originalSize) : 13
                                               weight:hasPrimary ? (older ? NSFontWeightMedium : NSFontWeightSemibold) : NSFontWeightRegular],
        NSForegroundColorAttributeName: hasPrimary ? captionPrimaryInk() : captionSecondaryInk(),
        NSParagraphStyleAttributeName: paragraph,
    };
    NSMutableAttributedString *text = [[NSMutableAttributedString alloc] initWithString:primary attributes:primaryAttributes];
    if (hasOriginal) {
        [text appendAttributedString:[[NSAttributedString alloc] initWithString:@"\n" attributes:primaryAttributes]];
        NSMutableParagraphStyle *originalParagraph = [paragraph mutableCopy];
        originalParagraph.paragraphSpacing = older ? 12 : 0;
        [text appendAttributedString:[[NSAttributedString alloc] initWithString:original
            attributes:@{NSFontAttributeName: [NSFont systemFontOfSize:originalSize weight:hasPrimary ? NSFontWeightRegular : NSFontWeightSemibold],
                         NSForegroundColorAttributeName: hasPrimary ? captionSecondaryInk() : captionPrimaryInk(),
                         NSParagraphStyleAttributeName: originalParagraph}]];
    }
    return text;
}

@implementation MalimanaCaptionPanel

- (void)renderCaptionKeepingScroll:(BOOL)keepScroll {
    NSDictionary *frame = self.frameData;
    NSDictionary *caption = frameCaption(frame);
    BOOL bilingual = [frame[@"bilingual"] boolValue];
    NSString *phase = frameString(frame, @"phase");
    NSString *status = frameString(frame, @"status");
    NSString *source = frameString(caption, @"source");
    NSArray *history = [frame[@"previous"] isKindOfClass:NSArray.class] ? frame[@"previous"] : @[];
    NSUInteger count = MIN(history.count, (NSUInteger)self.recentCount - 1);
    BOOL mixed = NO;
    for (NSUInteger i = history.count - count; i < history.count; i++) {
        NSString *earlier = frameString(history[i], @"source");
        if (earlier.length && ![earlier isEqualToString:source]) mixed = YES;
    }
    if (mixed) source = @"마이크 + 시스템 소리";
    self.statusField.stringValue = source.length && status.length ? [NSString stringWithFormat:@"%@  |  %@", status, source]
        : source.length ? source : status;
    self.statusField.toolTip = self.statusField.stringValue;
    self.statusField.textColor = [phase isEqualToString:@"capturing"]
        ? [NSColor colorWithSRGBRed:0.59 green:0.85 blue:0.96 alpha:1] : captionSecondaryInk();
    self.originalButton.hidden = !bilingual;
    BOOL paused = [phase isEqualToString:@"paused"];
    self.pauseButton.title = paused ? @"재개" : @"일시정지";
    self.pauseButton.enabled = paused || [phase isEqualToString:@"capturing"];
    self.stopButton.enabled = ![phase isEqualToString:@"idle"] && ![phase isEqualToString:@"stopping"];

    BOOL showOriginal = bilingual && self.originalButton.state == NSControlStateValueOn;
    NSInteger originalSize = bilingual ? self.originalSize : self.singleLanguageSize;
    checkChoice([self.options itemWithTitle:@"원문 크기"].submenu, originalSize);
    NSMutableAttributedString *text = [[NSMutableAttributedString alloc] init];
    for (NSUInteger i = history.count - count; i <= history.count; ++i) {
        NSDictionary *row = i == history.count ? caption : history[i];
        if (text.length) {
            NSDictionary *attrs = [text attributesAtIndex:text.length - 1 effectiveRange:NULL];
            [text appendAttributedString:[[NSAttributedString alloc] initWithString:@"\n" attributes:attrs]];
        }
        NSString *input = frameString(row, @"source");
        if (mixed && input.length) {
            [text appendAttributedString:[[NSAttributedString alloc] initWithString:[input stringByAppendingString:@"  "]
                attributes:@{NSFontAttributeName: [NSFont systemFontOfSize:12 weight:NSFontWeightMedium],
                    NSForegroundColorAttributeName: captionSecondaryInk()}]];
        }
        [text appendAttributedString:captionText(row, bilingual, showOriginal,
            originalSize, self.translatedSize, i < history.count)];
    }
    if (![self.captionView.textStorage isEqualToAttributedString:text]) {
        NSClipView *clip = self.captionView.enclosingScrollView.contentView;
        NSPoint origin = clip.bounds.origin;
        [self.captionView.textStorage setAttributedString:text];
        if (count > 0) {
            [self.captionView scrollRangeToVisible:NSMakeRange(text.length, 0)];
        } else if (keepScroll && origin.y > 0) {
            [self.captionView.layoutManager ensureLayoutForTextContainer:self.captionView.textContainer];
            [clip scrollToPoint:[clip constrainBoundsRect:(NSRect){origin, clip.bounds.size}].origin];
            [self.captionView.enclosingScrollView reflectScrolledClipView:clip];
        } else {
            [self.captionView scrollRangeToVisible:NSMakeRange(0, 0)];
        }
        NSAccessibilityPostNotification(self.captionView, NSAccessibilityValueChangedNotification);
    }
}

- (void)cancelPendingFrame {
    [self.readingTimer invalidate];
    self.readingTimer = nil;
    self.pendingFrame = nil;
}

- (void)displayFrame:(NSDictionary *)frame {
    NSDictionary *previousCaption = frameCaption(self.frameData);
    NSDictionary *caption = frameCaption(frame);
    NSNumber *sequence = caption[@"sequence"];
    BOOL bilingual = [frame[@"bilingual"] boolValue];
    BOOL sameStream = self.frameData &&
        [self.frameData[@"sessionGeneration"] isEqual:frame[@"sessionGeneration"]] &&
        [self.frameData[@"bilingual"] boolValue] == bilingual;
    BOOL sameCaption = sameStream && [sequence isEqual:previousCaption[@"sequence"]];
    if (!sameStream || !caption) {
        self.readingUntil = 0;
        self.lastReadSequence = nil;
    }
    NSTimeInterval remaining = self.readingUntil - NSProcessInfo.processInfo.systemUptime;
    if (caption && !sameCaption && remaining > 0) {
        self.pendingFrame = frame;
        if (!self.readingTimer) {
            __weak MalimanaCaptionPanel *panel = self;
            self.readingTimer = [NSTimer timerWithTimeInterval:remaining repeats:NO block:^(NSTimer *timer) {
                MalimanaCaptionPanel *strongPanel = panel;
                if (strongPanel.readingTimer != timer) return;
                strongPanel.readingTimer = nil;
                [strongPanel displayFrame:strongPanel.pendingFrame];
            }];
            [NSRunLoop.mainRunLoop addTimer:self.readingTimer forMode:NSRunLoopCommonModes];
        }
        // Keep just the visible text while the latest status and controls update.
        NSMutableDictionary *visibleFrame = [frame mutableCopy];
        visibleFrame[@"caption"] = previousCaption;
        visibleFrame[@"previous"] = self.frameData[@"previous"] ?: @[];
        self.frameData = visibleFrame;
        [self renderCaptionKeepingScroll:YES];
        return;
    }

    [self cancelPendingFrame];
    self.frameData = frame;
    [self renderCaptionKeepingScroll:sameCaption];

    BOOL showOriginal = self.originalButton.state == NSControlStateValueOn;
    NSString *text = readableText(caption, bilingual, showOriginal);
    // A fallback to a previously read translation must not delay a newer caption.
    BOOL canHold = !self.lastReadSequence || [sequence compare:self.lastReadSequence] == NSOrderedDescending ||
        (sameCaption && [sequence isEqual:self.lastReadSequence]);
    if (!text.length || !canHold) {
        self.readingUntil = 0;
    } else if (!sameCaption || ![text isEqualToString:readableText(previousCaption, bilingual, showOriginal)]) {
        self.lastReadSequence = sequence;
        self.readingUntil = NSProcessInfo.processInfo.systemUptime + captionReadingTime;
    }
}

- (void)clearCaption {
    [self cancelPendingFrame];
    self.readingUntil = 0;
    self.lastReadSequence = nil;
    self.frameData = nil;
    self.ignoresMouseEvents = NO;
    self.mouseItem.state = NSControlStateValueOff;
    self.captionView.string = @"";
}

- (BOOL)windowShouldClose:(NSWindow *)sender {
    (void)sender;
    malimana_caption_panel_hide();
    malimana_caption_panel_action(self.controlID, 3);
    return NO;
}

- (void)originalChanged:(id)sender {
    (void)sender;
    NSDictionary *caption = frameCaption(self.frameData);
    BOOL showOriginal = self.originalButton.state == NSControlStateValueOn;
    if (!readableText(caption, YES, showOriginal).length) {
        self.readingUntil = 0;
        if (self.pendingFrame) {
            [self displayFrame:self.pendingFrame];
            return;
        }
    }
    [self renderCaptionKeepingScroll:NO];
}

- (void)pauseOrResume:(id)sender {
    (void)sender;
    BOOL paused = [frameString(self.frameData, @"phase") isEqualToString:@"paused"];
    malimana_caption_panel_action(self.controlID, paused ? 1 : 0);
}

- (void)stopCaptions:(id)sender {
    (void)sender;
    malimana_caption_panel_action(self.controlID, 2);
}

- (void)togglePin:(NSMenuItem *)sender {
    BOOL pin = self.level != NSFloatingWindowLevel;
    self.floatingPanel = pin;
    self.level = pin ? NSFloatingWindowLevel : NSNormalWindowLevel;
    sender.state = pin ? NSControlStateValueOn : NSControlStateValueOff;
    [NSUserDefaults.standardUserDefaults setBool:!pin forKey:@"captionOverlayNormalLevel"];
}

- (void)arrangePanel:(NSMenuItem *)sender {
    NSScreen *screen = self.screen ?: NSScreen.mainScreen;
    if (!screen) return;
    NSRect area = NSInsetRect(screen.visibleFrame, 12, 12);
    NSRect frame = self.frame;
    if (sender.tag == 2) frame.size = NSMakeSize(580, 190);
    if (sender.tag == 3) frame.size = NSMakeSize(NSWidth(area) * 0.85, MAX(240,NSHeight(frame)));
    frame.size.width = MIN(NSWidth(area), MAX(390,NSWidth(frame)));
    frame.size.height = MIN(NSHeight(area), MAX(160,NSHeight(frame)));
    frame.origin.x = floor(NSMidX(area)-NSWidth(frame)/2);
    if (sender.tag == 0) frame.origin.y=NSMaxY(area)-NSHeight(frame);
    else if (sender.tag == 1) frame.origin.y=NSMinY(area);
    else frame.origin.y=MAX(NSMinY(area), MIN(frame.origin.y,NSMaxY(area)-NSHeight(frame)));
    [self setFrame:frame display:YES];
    [self savePosition];
}

- (void)chooseFontSize:(NSMenuItem *)sender {
    self.fontSizeOffset = sender.tag;
    self.originalSize = 14 + sender.tag;
    self.translatedSize = 20 + sender.tag;
    self.singleLanguageSize = self.translatedSize;
    checkChoice(sender.menu, sender.tag);
    checkChoice([self.options itemWithTitle:@"원문 크기"].submenu, self.originalSize);
    checkChoice([self.options itemWithTitle:@"번역문 크기"].submenu, self.translatedSize);
    NSUserDefaults *prefs = NSUserDefaults.standardUserDefaults;
    [prefs setInteger:sender.tag forKey:@"captionOverlayFontOffset"];
    [prefs removeObjectForKey:@"captionOverlayOriginalSize"];
    [prefs setInteger:self.translatedSize forKey:@"captionOverlayTranslatedSize"];
    [self renderCaptionKeepingScroll:YES];
}

- (void)selectChoice:(NSMenuItem *)sender {
    NSString *key = sender.representedObject;
    NSInteger value = sender.tag;
    [NSUserDefaults.standardUserDefaults setInteger:value forKey:key];
    checkChoice(sender.menu, value);
    if ([key isEqualToString:@"captionOverlayOpacity"]) {
        applyBackground(self, value);
        return;
    }
    if ([key isEqualToString:@"captionOverlayRecentCount"]) {
        self.recentCount = value;
        // Grow once on explicit selection so short bilingual pairs fit. Manual
        // resizing stays in control as captions arrive and the window reopens.
        if (self.screen && value > 1) {
            NSRect area = self.screen.visibleFrame;
            NSRect rect = self.frame;
            CGFloat target = 88 + value * (self.originalSize + self.translatedSize + 26);
            rect.size.height = MAX(NSHeight(rect), MIN(target, NSHeight(area) * 0.75));
            rect.origin.y = MAX(NSMinY(area), MIN(NSMinY(rect), NSMaxY(area) - NSHeight(rect)));
            [self setFrame:rect display:YES];
            [self savePosition];
        }
    } else {
        if ([key isEqualToString:@"captionOverlayOriginalSize"]) self.singleLanguageSize = self.originalSize = value;
        else self.translatedSize = value;
        checkChoice([self.options itemWithTitle:@"글자 크기"].submenu, -1);
    }
    [self renderCaptionKeepingScroll:NO];
}

- (void)toggleMouse:(id)sender {
    (void)sender;
    self.ignoresMouseEvents = !self.ignoresMouseEvents;
    self.mouseItem.state = self.ignoresMouseEvents ? NSControlStateValueOn : NSControlStateValueOff;
    malimana_caption_panel_action(self.controlID, self.ignoresMouseEvents ? 4 : 5);
}

- (void)hideForSharing:(id)sender {
    (void)sender;
    self.sharingHidden = YES;
    malimana_caption_panel_hide();
    malimana_caption_panel_action(self.controlID, 6);
}

- (void)savePosition {
    if (self.visible && !self.inLiveResize) {
        [NSUserDefaults.standardUserDefaults setObject:NSStringFromRect(self.frame) forKey:@"captionOverlayFrame"];
    }
}

- (void)windowDidMove:(NSNotification *)note { [self savePosition]; }
- (void)windowDidEndLiveResize:(NSNotification *)note { [self savePosition]; }

@end

static MalimanaCaptionPanel *makeCaptionPanel(void) {
    MalimanaCaptionPanel *panel = [[MalimanaCaptionPanel alloc]
        initWithContentRect:NSMakeRect(0, 0, 580, 158)
        styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                   NSWindowStyleMaskResizable | NSWindowStyleMaskNonactivatingPanel)
        backing:NSBackingStoreBuffered defer:NO];
    panel.title = @"Malimana · 실시간 자막";
    panel.titlebarAppearsTransparent = YES;
    panel.delegate = panel;
    BOOL pinned = ![NSUserDefaults.standardUserDefaults boolForKey:@"captionOverlayNormalLevel"];
    panel.floatingPanel = pinned;
    panel.level = pinned ? NSFloatingWindowLevel : NSNormalWindowLevel;
    NSInteger offset = [NSUserDefaults.standardUserDefaults integerForKey:@"captionOverlayFontOffset"];
    panel.fontSizeOffset = offset == 3 || offset == 6 ? offset : 0;
    panel.becomesKeyOnlyIfNeeded = YES;
    panel.hidesOnDeactivate = NO;
    panel.releasedWhenClosed = NO;
    panel.excludedFromWindowsMenu = YES;
    panel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
        NSWindowCollectionBehaviorFullScreenAuxiliary;
    panel.contentMinSize = NSMakeSize(370, 128);
    panel.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    NSArray *opacities = @[@20, @40, @60, @80, @90, @100];
    NSArray *counts = @[@1, @2, @3, @4, @5];
    NSArray *originalSizes = @[@12, @14, @17, @20, @23, @24, @26, @28];
    NSArray *translatedSizes = @[@16, @20, @23, @26, @30, @34];
    NSInteger opacity = savedChoice(@"captionOverlayOpacity", opacities, 100);
    applyBackground(panel, opacity);
    panel.originalSize = savedChoice(@"captionOverlayOriginalSize", originalSizes, 14 + panel.fontSizeOffset);
    panel.singleLanguageSize = savedChoice(@"captionOverlayOriginalSize", originalSizes, 20 + panel.fontSizeOffset);
    panel.translatedSize = savedChoice(@"captionOverlayTranslatedSize", translatedSizes, 20 + panel.fontSizeOffset);
    panel.recentCount = savedChoice(@"captionOverlayRecentCount", counts, 1);
    [panel standardWindowButton:NSWindowZoomButton].enabled = NO;

    NSTextField *status = [NSTextField labelWithString:@""];
    status.font = [NSFont systemFontOfSize:12 weight:NSFontWeightMedium];
    status.textColor = captionSecondaryInk();
    status.lineBreakMode = NSLineBreakByTruncatingTail;
    [status setContentCompressionResistancePriority:NSLayoutPriorityDefaultLow forOrientation:NSLayoutConstraintOrientationHorizontal];
    panel.statusField = status;
    panel.originalButton = [NSButton checkboxWithTitle:@"원문 함께" target:panel action:@selector(originalChanged:)];
    panel.originalButton.state = NSControlStateValueOn;
    panel.pauseButton = [NSButton buttonWithTitle:@"일시정지" target:panel action:@selector(pauseOrResume:)];
    panel.stopButton = [NSButton buttonWithTitle:@"중지" target:panel action:@selector(stopCaptions:)];
    NSPopUpButton *displayOptions = [[NSPopUpButton alloc] initWithFrame:NSZeroRect pullsDown:YES];
    [displayOptions addItemWithTitle:@"보기"];
    displayOptions.accessibilityLabel = @"작은 자막 창 보기 설정";
    NSMenuItem *pin = [displayOptions.menu addItemWithTitle:@"항상 위에 표시" action:@selector(togglePin:) keyEquivalent:@""];
    pin.target = panel;
    pin.state = pinned ? NSControlStateValueOn : NSControlStateValueOff;
    NSMenuItem *size = [displayOptions.menu addItemWithTitle:@"글자 크기" action:nil keyEquivalent:@""];
    size.submenu = [[NSMenu alloc] initWithTitle:@"글자 크기"];
    NSArray<NSString *> *sizes = @[@"기본", @"크게", @"아주 크게"];
    for (NSInteger index = 0; index < (NSInteger)sizes.count; index++) {
        NSMenuItem *choice = [size.submenu addItemWithTitle:sizes[index] action:@selector(chooseFontSize:) keyEquivalent:@""];
        choice.target = panel;
        choice.tag = index * 3;
        choice.state = choice.tag == panel.fontSizeOffset ? NSControlStateValueOn : NSControlStateValueOff;
    }
    panel.options = displayOptions.menu;
    NSArray<NSString *> *layoutChoices = @[@"화면 상단", @"화면 하단", @"기본 크기", @"넓게 보기"];
    for (NSInteger i = 0; i < (NSInteger)layoutChoices.count; ++i) {
        NSMenuItem *choice = [panel.options addItemWithTitle:layoutChoices[i] action:@selector(arrangePanel:) keyEquivalent:@""];
        choice.target=panel;
        choice.tag=i;
    }
    [panel.options addItem:NSMenuItem.separatorItem];
    if (panel.originalSize != 14 + panel.fontSizeOffset || panel.translatedSize != 20 + panel.fontSizeOffset)
        checkChoice(size.submenu, -1);
    addChoices(panel, @"원문 크기", @"captionOverlayOriginalSize", originalSizes, @" pt", panel.originalSize);
    addChoices(panel, @"번역문 크기", @"captionOverlayTranslatedSize", translatedSizes, @" pt", panel.translatedSize);
    addChoices(panel, @"최근 발언", @"captionOverlayRecentCount", counts, @"개", panel.recentCount);
    addChoices(panel, @"배경 불투명도", @"captionOverlayOpacity", opacities, @"%", opacity);
    [panel.options addItem:NSMenuItem.separatorItem];
    panel.mouseItem = [panel.options addItemWithTitle:@"마우스 통과" action:@selector(toggleMouse:) keyEquivalent:@""];
    panel.mouseItem.target = panel;
    panel.mouseItem.toolTip = @"⌃⌥⌘M 또는 메인 창에서 해제할 수 있습니다.";
    NSMenuItem *share = [panel.options addItemWithTitle:@"화면 공유 전 작은 창 숨기기" action:@selector(hideForSharing:) keyEquivalent:@""];
    share.target = panel;
    share.toolTip = @"이 Mac에서도 작은 창이 숨겨집니다. 메인 창에서 해제하세요.";
    NSStackView *actions = [NSStackView stackViewWithViews:@[panel.originalButton, displayOptions, panel.pauseButton, panel.stopButton]];
    actions.orientation = NSUserInterfaceLayoutOrientationHorizontal;
    actions.spacing = 8;
    for (NSView *control in actions.arrangedSubviews) {
        [control setContentCompressionResistancePriority:NSLayoutPriorityRequired forOrientation:NSLayoutConstraintOrientationHorizontal];
    }

    NSBox *divider = [[NSBox alloc] init];
    divider.boxType = NSBoxSeparator;

    NSScrollView *reader = [[NSScrollView alloc] init];
    reader.hasVerticalScroller = YES;
    reader.autohidesScrollers = YES;
    reader.drawsBackground = NO;
    NSTextView *view = [[NSTextView alloc] initWithFrame:NSMakeRect(0, 0, 540, 96)];
    view.editable = NO;
    view.selectable = YES;
    view.drawsBackground = NO;
    view.verticallyResizable = YES;
    view.horizontallyResizable = NO;
    view.autoresizingMask = NSViewWidthSizable;
    view.textContainer.widthTracksTextView = YES;
    view.textContainer.lineFragmentPadding = 0;
    view.textContainerInset = NSMakeSize(0, 3);
    view.accessibilityLabel = @"실시간 자막 문장";
    reader.documentView = view;
    panel.captionView = view;
    NSView *content = panel.contentView;
    for (NSView *subview in @[status, actions, divider, reader]) {
        subview.translatesAutoresizingMaskIntoConstraints = NO;
        [content addSubview:subview];
    }
    [NSLayoutConstraint activateConstraints:@[
        [status.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:16],
        [status.centerYAnchor constraintEqualToAnchor:actions.centerYAnchor],
        [status.trailingAnchor constraintLessThanOrEqualToAnchor:actions.leadingAnchor constant:-12],
        [actions.topAnchor constraintEqualToAnchor:content.topAnchor constant:8],
        [actions.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-12],
        [divider.topAnchor constraintEqualToAnchor:actions.bottomAnchor constant:6],
        [divider.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:16],
        [divider.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-16],
        [divider.heightAnchor constraintEqualToConstant:1],
        [reader.topAnchor constraintEqualToAnchor:divider.bottomAnchor constant:6],
        [reader.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:16],
        [reader.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-16],
        [reader.bottomAnchor constraintEqualToAnchor:content.bottomAnchor constant:-10],
    ]];
    return panel;
}

static NSRect visibleScreenNearPointer(void) {
    NSPoint point = NSEvent.mouseLocation;
    for (NSScreen *screen in NSScreen.screens) {
        if (NSPointInRect(point, screen.frame)) return screen.visibleFrame;
    }
    return NSScreen.mainScreen.visibleFrame;
}

void malimana_caption_panel_render(uint32_t id, const uint8_t *bytes, size_t len, bool show, bool keyboardFocus) {
    NSDictionary *frame = [NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:len]
        options:0 error:NULL];
    if (![frame isKindOfClass:NSDictionary.class]) return;
    if (!captionPanel && !show) return;
    BOOL first = captionPanel == nil;
    if (first) captionPanel = makeCaptionPanel();
    if (!show && (captionPanel.controlID != id || captionPanel.sharingHidden)) return;
    if (show) {
        captionPanel.sharingHidden = NO;
        [captionPanel clearCaption];
    }
    captionPanel.controlID = id;
    [captionPanel displayFrame:frame];
    if (show) {
        NSRect screen = visibleScreenNearPointer();
        NSRect saved = captionPanel.frame;
        NSString *stored = [NSUserDefaults.standardUserDefaults stringForKey:@"captionOverlayFrame"];
        if (first && stored.length) saved = NSRectFromString(stored);
        BOOL onScreen = NO;
        CGFloat largest = 0;
        if ((!first || stored.length) && isfinite(NSMinX(saved)) && isfinite(NSMinY(saved)) &&
            isfinite(NSWidth(saved)) && isfinite(NSHeight(saved))) {
            for (NSScreen *candidate in NSScreen.screens) {
                NSRect area = NSIntersectionRect(saved, candidate.visibleFrame);
                CGFloat overlap = NSWidth(area) * NSHeight(area);
                if (overlap > largest) {
                    screen = candidate.visibleFrame;
                    largest = overlap;
                    onScreen = YES;
                }
            }
        }
        if (NSIsEmptyRect(saved) || !isfinite(NSWidth(saved)) || !isfinite(NSHeight(saved)))
            saved = captionPanel.frame;
        NSSize minSize = [captionPanel frameRectForContentRect:(NSRect){NSZeroPoint,captionPanel.contentMinSize}].size;
        saved.size.width = MIN(NSWidth(screen), MAX(minSize.width, NSWidth(saved)));
        saved.size.height = MIN(NSHeight(screen), MAX(minSize.height, NSHeight(saved)));
        if (!onScreen) saved.origin = NSMakePoint(NSMidX(screen) - NSWidth(saved)/2, NSMinY(screen) + 44);
        saved.origin.x = MIN(NSMaxX(screen) - NSWidth(saved), MAX(NSMinX(screen), NSMinX(saved)));
        saved.origin.y = MIN(NSMaxY(screen) - NSHeight(saved), MAX(NSMinY(screen), NSMinY(saved)));
        [captionPanel setFrame:saved display:NO];
        if (keyboardFocus && NSApp.isActive) {
            [captionPanel makeKeyAndOrderFront:nil];
            [captionPanel makeFirstResponder:captionPanel.originalButton.hidden ?
                (NSView *)captionPanel.captionView : captionPanel.originalButton];
        } else {
            [captionPanel orderFrontRegardless];
        }
    }
}

void malimana_caption_panel_mouse(uint32_t id) {
    if (captionPanel.visible && captionPanel.controlID == id) [captionPanel toggleMouse:nil];
}

void malimana_caption_panel_hide(void) {
    [captionPanel savePosition];
    [captionPanel orderOut:nil];
    [captionPanel clearCaption];
}

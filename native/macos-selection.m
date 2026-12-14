#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#include <math.h>
#include <stdint.h>
#include <stdatomic.h>
#include <unistd.h>

extern void malimana_selection_request(uint64_t generation, const char *text, size_t length, bool translateKorean);
void malimana_selection_show(uint64_t generation, const char *text, size_t length, int state);

enum SelectionDisplayState {
    SelectionLoading,
    SelectionResult,
    SelectionError,
    SelectionOriginal,
    SelectionOriginalCopyOnly,
};

@interface MalimanaSelectionPanel : NSPanel <NSWindowDelegate>
@property(nonatomic, strong) NSTextField *heading;
@property(nonatomic, strong) NSTextView *displayedText;
@property(nonatomic, strong) NSButton *textCopyButton;
@property(nonatomic, strong) NSButton *englishButton;
@property(nonatomic, strong) NSProgressIndicator *spinner;
- (void)displayMessage:(NSString *)message state:(enum SelectionDisplayState)state;
@end

// Monitor, gesture, and window state are owned by the AppKit main queue.
static id mouseMonitor;
static id activationObserver;
static dispatch_queue_t selectionReads;
static MalimanaSelectionPanel *selectionPanel;
static _Atomic uint64_t selectionGeneration;
static pid_t draggedFrom;
static CGPoint hitPoint;
static BOOL dragged;
static NSPoint popupAnchor;
static pid_t popupOwner;

static pid_t frontmostPID(void) {
    return NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
}

static BOOL selectionIsCurrent(uint64_t generation) {
    return mouseMonitor && generation == selectionGeneration && popupOwner &&
        frontmostPID() == popupOwner && AXIsProcessTrusted();
}

static void requestSelection(uint64_t generation, NSString *text, bool translateKorean) {
    const char *bytes = text.UTF8String;
    if (text && !bytes) return;
    malimana_selection_request(generation, bytes, [text lengthOfBytesUsingEncoding:NSUTF8StringEncoding],
                               translateKorean);
}

static void dismissSelection(void) {
    selectionGeneration++;
    BOOL hadSelection = popupOwner != 0;
    popupOwner = 0;
    [selectionPanel orderOut:nil];
    // A hidden panel should not retain the previous selection or translation.
    selectionPanel.displayedText.string = @"";
    [selectionPanel.spinner stopAnimation:nil];
    if (hadSelection) requestSelection(selectionGeneration, nil, false);
}

@implementation MalimanaSelectionPanel

- (void)displayMessage:(NSString *)message state:(enum SelectionDisplayState)state {
    BOOL isOriginal = state == SelectionOriginal || state == SelectionOriginalCopyOnly;
    BOOL canCopy = isOriginal || state == SelectionResult;
    BOOL loading = state == SelectionLoading;
    NSString *heading = @"번역 결과";
    if (isOriginal) heading = @"선택한 원문";
    else if (state == SelectionError) heading = @"번역 오류";
    else if (loading) heading = @"선택 번역";
    NSResponder *previousResponder = self.firstResponder;
    self.heading.stringValue = heading;
    self.displayedText.string = message ?: @"";
    self.displayedText.accessibilityLabel = heading;
    [self.displayedText scrollRangeToVisible:NSMakeRange(0, 0)];
    self.textCopyButton.title = isOriginal ? @"원문 복사" : @"결과 복사";
    self.textCopyButton.enabled = canCopy;
    self.textCopyButton.hidden = !canCopy;
    self.englishButton.hidden = !isOriginal;
    self.englishButton.enabled = state == SelectionOriginal;
    self.englishButton.toolTip = state == SelectionOriginalCopyOnly ? @"영어 번역은 2,000자까지 지원합니다." : nil;
    if (loading) [self.spinner startAnimation:nil];
    else [self.spinner stopAnimation:nil];
    if (self.isKeyWindow && ((self.textCopyButton.hidden && previousResponder == self.textCopyButton) ||
                            (self.englishButton.hidden && previousResponder == self.englishButton))) {
        [self makeFirstResponder:self.displayedText];
    }
}

- (BOOL)windowShouldClose:(NSWindow *)sender {
    (void)sender;
    dismissSelection();
    return NO;
}

- (void)copyDisplayedText:(id)sender {
    (void)sender;
    if (!self.textCopyButton.enabled || self.displayedText.string.length == 0) return;
    NSPasteboard *pasteboard = NSPasteboard.generalPasteboard;
    [pasteboard clearContents];
    if ([pasteboard setString:self.displayedText.string forType:NSPasteboardTypeString]) {
        self.textCopyButton.title = @"복사됨";
    }
}

- (void)translateToEnglish:(id)sender {
    (void)sender;
    uint64_t generation = selectionGeneration;
    if (self.englishButton.hidden || !self.englishButton.enabled ||
        !self.isVisible || !selectionIsCurrent(generation)) return;
    self.englishButton.enabled = NO;
    requestSelection(generation, self.displayedText.string, true);
}

@end

static MalimanaSelectionPanel *makeSelectionPanel(void) {
    MalimanaSelectionPanel *panel = [[MalimanaSelectionPanel alloc]
        initWithContentRect:NSMakeRect(0, 0, 398, 190)
        styleMask:(NSWindowStyleMaskTitled | NSWindowStyleMaskClosable |
                   NSWindowStyleMaskUtilityWindow | NSWindowStyleMaskNonactivatingPanel)
        backing:NSBackingStoreBuffered defer:NO];
    panel.title = @"Malimana · 선택 번역";
    panel.delegate = panel;
    panel.floatingPanel = YES;
    panel.becomesKeyOnlyIfNeeded = YES;
    panel.hidesOnDeactivate = NO;
    panel.releasedWhenClosed = NO;
    panel.collectionBehavior = NSWindowCollectionBehaviorTransient |
        NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;

    NSTextField *heading = [NSTextField labelWithString:@""];
    heading.font = [NSFont systemFontOfSize:14 weight:NSFontWeightSemibold];
    panel.heading = heading;

    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(0, 0, 366, 100)];
    scroll.hasVerticalScroller = YES;
    scroll.autohidesScrollers = YES;
    scroll.drawsBackground = NO;
    NSTextView *text = [[NSTextView alloc] initWithFrame:scroll.contentView.bounds];
    text.editable = NO;
    text.selectable = YES;
    text.drawsBackground = NO;
    text.font = [NSFont systemFontOfSize:15];
    NSMutableParagraphStyle *paragraph = [[NSMutableParagraphStyle alloc] init];
    paragraph.lineBreakStrategy = NSLineBreakStrategyHangulWordPriority;
    text.defaultParagraphStyle = paragraph;
    text.verticallyResizable = YES;
    text.horizontallyResizable = NO;
    text.autoresizingMask = NSViewWidthSizable;
    text.textContainer.widthTracksTextView = YES;
    text.textContainer.lineFragmentPadding = 0;
    text.accessibilityLabel = @"선택 번역 결과";
    scroll.documentView = text;
    panel.displayedText = text;

    NSProgressIndicator *spinner = [[NSProgressIndicator alloc] init];
    spinner.style = NSProgressIndicatorStyleSpinning;
    spinner.controlSize = NSControlSizeSmall;
    spinner.indeterminate = YES;
    spinner.displayedWhenStopped = NO;
    spinner.accessibilityLabel = @"번역 중";
    panel.spinner = spinner;

    NSButton *copy = [NSButton buttonWithTitle:@"결과 복사" target:panel action:@selector(copyDisplayedText:)];
    copy.bezelColor = NSColor.controlAccentColor;
    panel.textCopyButton = copy;

    NSButton *english = [NSButton buttonWithTitle:@"영어로 번역" target:panel action:@selector(translateToEnglish:)];
    english.hidden = YES;
    panel.englishButton = english;

    NSStackView *actions = [NSStackView stackViewWithViews:@[copy, english]];
    actions.orientation = NSUserInterfaceLayoutOrientationHorizontal;
    actions.spacing = 8;
    NSView *content = panel.contentView;
    for (NSView *subview in @[heading, spinner, scroll, actions]) {
        subview.translatesAutoresizingMaskIntoConstraints = NO;
        [content addSubview:subview];
    }
    [NSLayoutConstraint activateConstraints:@[
        [heading.topAnchor constraintEqualToAnchor:content.topAnchor constant:12],
        [heading.leadingAnchor constraintEqualToAnchor:content.leadingAnchor constant:16],
        [spinner.centerYAnchor constraintEqualToAnchor:heading.centerYAnchor],
        [spinner.trailingAnchor constraintEqualToAnchor:content.trailingAnchor constant:-16],
        [spinner.widthAnchor constraintEqualToConstant:16],
        [spinner.heightAnchor constraintEqualToConstant:16],
        [scroll.topAnchor constraintEqualToAnchor:heading.bottomAnchor constant:8],
        [scroll.leadingAnchor constraintEqualToAnchor:heading.leadingAnchor],
        [scroll.trailingAnchor constraintEqualToAnchor:spinner.trailingAnchor],
        [scroll.bottomAnchor constraintEqualToAnchor:actions.topAnchor constant:-10],
        [actions.leadingAnchor constraintEqualToAnchor:heading.leadingAnchor],
        [actions.trailingAnchor constraintLessThanOrEqualToAnchor:spinner.trailingAnchor],
        [actions.bottomAnchor constraintEqualToAnchor:content.bottomAnchor constant:-10],
        [actions.heightAnchor constraintGreaterThanOrEqualToConstant:32],
        [copy.widthAnchor constraintGreaterThanOrEqualToConstant:89],
        [english.widthAnchor constraintGreaterThanOrEqualToConstant:100],
    ]];
    return panel;
}

static void positionSelectionPanel(MalimanaSelectionPanel *panel, NSPoint point) {
    NSScreen *screen = NSScreen.mainScreen;
    for (NSScreen *candidate in NSScreen.screens) {
        if (NSPointInRect(point, candidate.frame)) {
            screen = candidate;
            break;
        }
    }
    if (!screen) return;
    NSRect bounds = screen.visibleFrame;
    NSRect frame = panel.frame;
    CGFloat x = MIN(MAX(point.x + 10, NSMinX(bounds)), MAX(NSMinX(bounds), NSMaxX(bounds) - frame.size.width));
    CGFloat y = point.y - frame.size.height - 12;
    if (y < NSMinY(bounds)) y = point.y + 12;
    y = MIN(MAX(y, NSMinY(bounds)), MAX(NSMinY(bounds), NSMaxY(bounds) - frame.size.height));
    [panel setFrameOrigin:NSMakePoint(x, y)];
}

static BOOL optionalAttribute(AXUIElementRef element, CFStringRef attribute, id *value) {
    CFTypeRef result = NULL;
    AXError error = AXUIElementCopyAttributeValue(element, attribute, &result);
    *value = CFBridgingRelease(result);
    return error == kAXErrorSuccess || error == kAXErrorAttributeUnsupported || error == kAXErrorNoValue;
}

static id axValue(AXUIElementRef element, CFStringRef attribute) {
    id value = nil;
    return optionalAttribute(element, attribute, &value) ? value : nil;
}

static id parameterizedValue(AXUIElementRef element, CFStringRef attribute, id argument) {
    CFTypeRef result = NULL;
    AXError error = AXUIElementCopyParameterizedAttributeValue(
        element, attribute, (__bridge CFTypeRef)argument, &result);
    id value = CFBridgingRelease(result);
    return error == kAXErrorSuccess ? value : nil;
}

static AXUIElementRef asAXElement(id value) {
    if (!value || CFGetTypeID((__bridge CFTypeRef)value) != AXUIElementGetTypeID()) return NULL;
    return (__bridge AXUIElementRef)value;
}

static BOOL isTextControl(id role) {
    return [role isEqual:(__bridge NSString *)kAXTextAreaRole] ||
        [role isEqual:(__bridge NSString *)kAXTextFieldRole];
}

static NSArray *safeTextPath(id node) {
    NSMutableArray *path = [NSMutableArray array];
    // Browser content can be buried under many groups before reaching its window.
    for (int depth = 0; node && depth < 64; ++depth) {
        AXUIElementRef element = asAXElement(node);
        if (!element) return nil;
        AXUIElementSetMessagingTimeout(element, 0.18f);
        id role = axValue(element, kAXRoleAttribute);
        id subrole = nil;
        if (!role || !optionalAttribute(element, kAXSubroleAttribute, &subrole)) return nil;
        if ([subrole isEqual:(__bridge NSString *)kAXSecureTextFieldSubrole]) return nil;
        if ([role isEqual:(__bridge NSString *)kAXWindowRole] ||
            [role isEqual:(__bridge NSString *)kAXApplicationRole]) return path;
        [path addObject:node];
        if (!optionalAttribute(element, kAXParentAttribute, &node)) return nil;
    }
    return node ? nil : path;
}

static BOOL boundsOverlap(id value, CGRect drag, BOOL fallback) {
    CGRect bounds;
    if (!value || CFGetTypeID((__bridge CFTypeRef)value) != AXValueGetTypeID() ||
        !AXValueGetValue((__bridge AXValueRef)value, kAXValueCGRectType, &bounds)) {
        return fallback;
    }
    return CGRectIntersectsRect(CGRectInset(bounds, -10, -10), drag);
}

static NSString *selectedTextOn(id node, CGRect drag, BOOL allowControlFallback) {
    AXUIElementRef element = asAXElement(node);
    id role = axValue(element, kAXRoleAttribute);
    id range = axValue(element, kAXSelectedTextRangeAttribute);
    CFRange offsets;
    if (range && CFGetTypeID((__bridge CFTypeRef)range) == AXValueGetTypeID() &&
        AXValueGetValue((__bridge AXValueRef)range, kAXValueCFRangeType, &offsets) &&
        offsets.length > 0 &&
        boundsOverlap(parameterizedValue(element, kAXBoundsForRangeParameterizedAttribute, range),
                      drag, allowControlFallback && isTextControl(role))) {
        id text = axValue(element, kAXSelectedTextAttribute);
        if ([text isKindOfClass:NSString.class] && [text length] > 0) return text;
    }

    if ([role isEqual:@"AXWebArea"]) {
        // Safari and Chromium document selections can use text markers instead
        // of an editable control's character range.
        id markers = axValue(element, CFSTR("AXSelectedTextMarkerRange"));
        if (markers && boundsOverlap(parameterizedValue(element, CFSTR("AXBoundsForTextMarkerRange"), markers), drag, NO)) {
            id text = parameterizedValue(element, CFSTR("AXStringForTextMarkerRange"), markers);
            if ([text isKindOfClass:NSString.class] && [text length] > 0) return text;
        }
    }
    return nil;
}

static NSString *readSelection(pid_t pid, CGPoint start, CGPoint end, BOOL *pageAccessMissing) {
    if (pageAccessMissing) *pageAccessMissing = NO;
    if (!AXIsProcessTrusted()) return nil;
    AXUIElementRef application = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(application, 0.18f);
    AXUIElementRef hit = NULL;
    AXError hitStatus = AXUIElementCopyElementAtPosition(application, start.x, start.y, &hit);
    id focus = nil;
    BOOL focusKnown = optionalAttribute(application, kAXFocusedUIElementAttribute, &focus);
    CFRelease(application);
    id clicked = CFBridgingRelease(hit);
    if (hitStatus != kAXErrorSuccess || !clicked || !focusKnown) return nil;

    AXUIElementRef clickedElement = asAXElement(clicked);
    if (!clickedElement) return nil;
    AXUIElementSetMessagingTimeout(clickedElement, 0.18f);
    id role = axValue(clickedElement, kAXRoleAttribute);
    if (!role) return nil;
    // A drag from whitespace or between inline elements can hit a group
    // rather than a text node. Accept its document selection by geometry.
    BOOL textHit = isTextControl(role) || [role isEqual:@"AXStaticText"] ||
        [role isEqual:@"AXLink"] || [role isEqual:@"AXHeading"];

    // Check both paths before asking either of them for selected text.
    NSArray *hitPath = safeTextPath(clicked);
    NSArray *focusPath = safeTextPath(focus);
    if (!hitPath || !focusPath) return nil;
    if (pageAccessMissing && !focus && [role isEqual:(__bridge NSString *)kAXScrollAreaRole]) {
        *pageAccessMissing = YES;
    }
    CGRect drag = CGRectInset(CGRectStandardize(CGRectMake(start.x, start.y, end.x - start.x, end.y - start.y)), -4, -4);
    for (id node in hitPath) {
        NSString *text = selectedTextOn(node, drag, textHit);
        if (text.length) return text;
    }
    for (id node in focusPath) {
        NSString *text = selectedTextOn(node, drag, NO);
        if (text.length) return text;
    }
    return nil;
}

static BOOL requestChromePageAccess(pid_t pid) {
    if (!AXIsProcessTrusted()) return NO;
    NSRunningApplication *browser = [NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    if (![browser.bundleIdentifier isEqualToString:@"com.google.Chrome"]) return NO;

    AXUIElementRef application = AXUIElementCreateApplication(pid);
    AXUIElementSetMessagingTimeout(application, 0.18f);
    // Reading the application role initializes Chromium's native accessibility.
    axValue(application, kAXRoleAttribute);
    CFStringRef attribute = CFSTR("AXEnhancedUserInterface");
    id state = axValue(application, attribute);
    if ([state isEqual:@NO]) {
        AXUIElementSetAttributeValue(application, attribute, kCFBooleanTrue);
        // Chrome can return NotImplemented after accepting the request.
        state = axValue(application, attribute);
    }
    CFRelease(application);
    return [state isEqual:@YES];
}

static void readDragSelection(pid_t pid, CGPoint start, CGPoint end, NSPoint anchor,
                              uint64_t generation, BOOL allowChromeRetry) {
    if (generation != atomic_load(&selectionGeneration)) return;
    BOOL pageAccessMissing = NO;
    NSString *text = readSelection(pid, start, end, allowChromeRetry ? &pageAccessMissing : NULL);
    if (!text.length) {
        if (pageAccessMissing && generation == atomic_load(&selectionGeneration) && requestChromePageAccess(pid)) {
            // Chromium waits two seconds before enabling the web accessibility tree.
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 3 * NSEC_PER_SEC), selectionReads, ^{
                readDragSelection(pid, start, end, anchor, generation, NO);
            });
        }
        return;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!mouseMonitor || generation != selectionGeneration || frontmostPID() != pid) return;
        popupAnchor = anchor;
        popupOwner = pid;
        requestSelection(generation, text, false);
    });
}

static void handleSelectionEvent(NSEvent *event) {
    if (!event.CGEvent) return;
    CGPoint location = CGEventGetLocation(event.CGEvent);
    if (event.type == NSEventTypeLeftMouseDown) {
        dismissSelection();
        dragged = NO;
        draggedFrom = 0;
        hitPoint = location;
        draggedFrom = frontmostPID();
        if (draggedFrom == getpid()) draggedFrom = 0;
    } else if (event.type == NSEventTypeLeftMouseDragged && draggedFrom) {
        if (hypot(location.x - hitPoint.x, location.y - hitPoint.y) >= 5) dragged = YES;
    } else if (event.type == NSEventTypeLeftMouseUp) {
        pid_t pid = dragged ? draggedFrom : 0;
        draggedFrom = 0;
        dragged = NO;
        if (!pid) return;

        uint64_t generation = selectionGeneration;
        NSPoint anchor = NSMakePoint(location.x, NSMaxY(NSScreen.screens.firstObject.frame) - location.y);
        CGPoint point = hitPoint;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 90 * NSEC_PER_MSEC), dispatch_get_main_queue(), ^{
            if (!mouseMonitor || generation != selectionGeneration || frontmostPID() != pid) return;
            dispatch_async(selectionReads, ^{
                readDragSelection(pid, point, location, anchor, generation, YES);
            });
        });
    }
}

bool malimana_selection_trusted(void) {
    return AXIsProcessTrusted();
}

bool malimana_selection_set_enabled(bool enabled, bool prompt) {
    __block BOOL running = NO;
    void (^change)(void) = ^{
        if (!enabled) {
            if (mouseMonitor) [NSEvent removeMonitor:mouseMonitor];
            mouseMonitor = nil;
            if (activationObserver) {
                [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:activationObserver];
                activationObserver = nil;
            }
            dragged = NO;
            draggedFrom = 0;
            dismissSelection();
            return;
        }
        NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @(prompt)};
        if (!AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options)) return;
        if (!mouseMonitor) {
            if (!selectionReads) {
                selectionReads = dispatch_queue_create("app.malimana.selected-text", DISPATCH_QUEUE_SERIAL);
            }
            mouseMonitor = [NSEvent addGlobalMonitorForEventsMatchingMask:
                (NSEventMaskLeftMouseDown | NSEventMaskLeftMouseDragged | NSEventMaskLeftMouseUp)
                handler:^(NSEvent *event) { handleSelectionEvent(event); }];
            if (mouseMonitor) {
                activationObserver = [NSWorkspace.sharedWorkspace.notificationCenter
                    addObserverForName:NSWorkspaceDidActivateApplicationNotification
                    object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *notice) {
                        (void)notice;
                        dismissSelection();
                    }];
            }
        }
        running = mouseMonitor != nil;
    };
    if (NSThread.isMainThread) change();
    else dispatch_sync(dispatch_get_main_queue(), change);
    return running;
}

void malimana_selection_show(uint64_t generation, const char *text, size_t length, int state) {
    NSString *message = [[NSString alloc] initWithBytes:text length:length encoding:NSUTF8StringEncoding];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!selectionIsCurrent(generation)) return;
        if (!selectionPanel) selectionPanel = makeSelectionPanel();
        if (!selectionPanel.isVisible) positionSelectionPanel(selectionPanel, popupAnchor);
        [selectionPanel displayMessage:message state:(enum SelectionDisplayState)state];
        [selectionPanel orderFrontRegardless];
    });
}

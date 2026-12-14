#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#include <assert.h>

// Replace the AX boundary so these cases run without touching other apps.
static AXUIElementRef application;
static AXUIElementRef hit;
static AXUIElementRef parent;
static AXUIElementRef focused;
static BOOL secureParent;
static BOOL webDocument;
static BOOL groupedWebHit;
static BOOL webFocusOnly;
static BOOL deeplyNestedWebHit;
static BOOL webContentUnavailable;
static BOOL unrelatedSelection;
static BOOL trusted = YES;
static int textReads;
enum { FirstWebWrapper = 201, LastWebWrapper = 222 };

static Boolean fakeTrusted(void) { return trusted; }
static AXUIElementRef fakeApplication(pid_t pid) { (void)pid; return CFRetain(application); }
static AXError fakeTimeout(AXUIElementRef node, float seconds) { (void)node; (void)seconds; return kAXErrorSuccess; }
static AXError fakeHit(AXUIElementRef app, float x, float y, AXUIElementRef *result) {
    (void)app; (void)x; (void)y;
    *result = CFRetain(hit);
    return kAXErrorSuccess;
}

static AXError fakeAttribute(AXUIElementRef node, CFStringRef attribute, CFTypeRef *result) {
    pid_t pid = 0;
    AXUIElementGetPid(node, &pid);
    BOOL isWebWrapper = pid >= FirstWebWrapper && pid <= LastWebWrapper;
    if (CFEqual(attribute, kAXFocusedUIElementAttribute)) {
        if (webContentUnavailable) return kAXErrorNoValue;
        *result = CFRetain(webFocusOnly ? parent : unrelatedSelection ? focused : hit);
    } else if (CFEqual(attribute, kAXRoleAttribute)) {
        *result = CFRetain(node == parent && webDocument ? CFSTR("AXWebArea") :
            node == hit && webContentUnavailable ? kAXScrollAreaRole :
            isWebWrapper || (node == hit && groupedWebHit) ? kAXGroupRole :
            node == hit && (secureParent || webDocument) ? kAXStaticTextRole : kAXTextAreaRole);
    } else if (CFEqual(attribute, kAXSubroleAttribute) && node == parent && secureParent) {
        *result = CFRetain(kAXSecureTextFieldSubrole);
    } else if (CFEqual(attribute, kAXParentAttribute) && isWebWrapper) {
        *result = pid == LastWebWrapper ? CFRetain(parent) : AXUIElementCreateApplication(pid + 1);
    } else if (CFEqual(attribute, kAXParentAttribute) && node == hit &&
               ((webDocument && !webFocusOnly && !webContentUnavailable) || secureParent)) {
        *result = deeplyNestedWebHit ? AXUIElementCreateApplication(FirstWebWrapper) : CFRetain(parent);
    } else if (CFEqual(attribute, kAXSelectedTextRangeAttribute) && !webDocument &&
               (!unrelatedSelection || node == focused)) {
        CFRange range = CFRangeMake(0, 20);
        *result = AXValueCreate(kAXValueCFRangeType, &range);
    } else if (CFEqual(attribute, kAXSelectedTextAttribute)) {
        textReads++;
        *result = CFRetain(CFSTR("The selected sentence"));
    } else if (node == parent && webDocument && CFEqual(attribute, CFSTR("AXSelectedTextMarkerRange"))) {
        *result = CFRetain(CFSTR("test-range"));
    } else {
        return kAXErrorNoValue;
    }
    return kAXErrorSuccess;
}

static AXError fakeParameterized(AXUIElementRef node, CFStringRef attribute,
                                 CFTypeRef argument, CFTypeRef *result) {
    (void)argument;
    if (CFEqual(attribute, kAXBoundsForRangeParameterizedAttribute) ||
        CFEqual(attribute, CFSTR("AXBoundsForTextMarkerRange"))) {
        CGRect bounds = node == focused ? CGRectMake(700, 700, 100, 22) : CGRectMake(20, 30, 160, 22);
        *result = AXValueCreate(kAXValueCGRectType, &bounds);
    } else if (CFEqual(attribute, CFSTR("AXStringForTextMarkerRange"))) {
        textReads++;
        *result = CFRetain(CFSTR("Order 42 – 배송 준비 is ready."));
    } else {
        return kAXErrorNoValue;
    }
    return kAXErrorSuccess;
}

#define AXIsProcessTrusted fakeTrusted
#define AXUIElementCreateApplication fakeApplication
#define AXUIElementSetMessagingTimeout fakeTimeout
#define AXUIElementCopyElementAtPosition fakeHit
#define AXUIElementCopyAttributeValue fakeAttribute
#define AXUIElementCopyParameterizedAttributeValue fakeParameterized
#import "../macos-selection.m"
#undef AXUIElementCreateApplication

void malimana_selection_request(uint64_t generation, const char *text, size_t length, bool translateKorean) {
    (void)generation;
    (void)text;
    (void)length;
    (void)translateKorean;
}

int main(void) {
    @autoreleasepool {
        application = AXUIElementCreateApplication(101);
        hit = AXUIElementCreateApplication(102);
        parent = AXUIElementCreateApplication(103);
        focused = AXUIElementCreateApplication(104);
        CGPoint start = CGPointMake(25, 40), end = CGPointMake(160, 40);

        assert([readSelection(101, start, end, NULL) isEqualToString:@"The selected sentence"]);
        webDocument = YES;
        assert([readSelection(101, start, end, NULL) isEqualToString:@"Order 42 – 배송 준비 is ready."]);

        groupedWebHit = YES;
        // The drag can begin in whitespace between two rendered text nodes.
        assert([readSelection(101, start, end, NULL) isEqualToString:@"Order 42 – 배송 준비 is ready."]);
        groupedWebHit = NO;

        // Browser results can have over twenty ancestors between the hit and the window.
        deeplyNestedWebHit = YES;
        assert([readSelection(101, start, end, NULL) isEqualToString:@"Order 42 – 배송 준비 is ready."]);
        int beforeNestedSecure = textReads;
        secureParent = YES;
        assert(readSelection(101, start, end, NULL) == nil);
        assert(textReads == beforeNestedSecure);
        secureParent = NO;
        deeplyNestedWebHit = NO;

        webFocusOnly = YES;
        assert([readSelection(101, start, end, NULL) isEqualToString:@"Order 42 – 배송 준비 is ready."]);
        int beforeUnrelated = textReads;
        assert(readSelection(101, CGPointMake(500, 500), CGPointMake(610, 500), NULL) == nil);
        assert(textReads == beforeUnrelated);
        webFocusOnly = NO;

        // Chrome can expose its scroll area before it exposes the webpage.
        webContentUnavailable = YES;
        BOOL pageAccessMissing = NO;
        assert(readSelection(101, start, end, &pageAccessMissing) == nil);
        assert(pageAccessMissing);
        secureParent = YES;
        assert(readSelection(101, start, end, &pageAccessMissing) == nil);
        assert(!pageAccessMissing);
        secureParent = NO;
        webContentUnavailable = NO;
        assert([readSelection(101, start, end, &pageAccessMissing) isEqualToString:
            @"Order 42 – 배송 준비 is ready."]);
        assert(!pageAccessMissing);

        int before = textReads;
        webDocument = NO;
        unrelatedSelection = YES;
        assert(readSelection(101, start, end, NULL) == nil);
        unrelatedSelection = NO;
        secureParent = YES;
        assert(readSelection(101, start, end, NULL) == nil);
        secureParent = NO;
        trusted = NO;
        assert(readSelection(101, start, end, NULL) == nil);
        assert(textReads == before);

        CFRelease(application);
        CFRelease(hit);
        CFRelease(parent);
        CFRelease(focused);
    }
    return 0;
}

// Tauri's macOS delegate handles applicationWillTerminate: but has no quit veto.
// Send normal AppKit quit requests (including Dock and Command-Q) through the
// main window's close request, where the editor can save or discard its draft.
#import <AppKit/AppKit.h>
#import <objc/runtime.h>

static __weak NSWindow *editor;
static NSApplicationTerminateReply shouldTerminate(id self, SEL selector, NSApplication *app) {
    (void)self;
    (void)selector;
    (void)app;
    NSWindow *window = editor;
    if (!window) return NSTerminateNow;
    dispatch_async(dispatch_get_main_queue(), ^{
        [window makeKeyAndOrderFront:nil];
        [window performClose:nil];
    });
    return NSTerminateCancel;
}

bool malimana_install_quit_guard(NSWindow *window) {
    id delegate = NSApp.delegate;
    if (!delegate || !window) return false;
    SEL selector = @selector(applicationShouldTerminate:);
    struct objc_method_description method =
        protocol_getMethodDescription(@protocol(NSApplicationDelegate), selector, NO, YES);
    if (!method.types || !class_addMethod(object_getClass(delegate), selector,
                                          (IMP)shouldTerminate, method.types)) return false;
    editor = window;
    // AppKit caches optional delegate callbacks when assigning the delegate.
    NSApp.delegate = nil;
    NSApp.delegate = delegate;
    return true;
}

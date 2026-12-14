#import <AppKit/AppKit.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/pwr_mgt/IOPM.h>

// App-lifetime observers, installed once on AppKit's main thread.
static void (*pauseCaptions)(void);
static IONotificationPortRef port;
static io_object_t lidObserver;
static BOOL lidClosed;

static void lidChanged(void *context, io_service_t service, natural_t message, void *argument) {
    (void)context;
    (void)service;
    if (message != kIOPMMessageClamshellStateChange) return;
    BOOL closed = ((uintptr_t)argument & kClamshellStateBit) != 0;
    BOOL closing = closed && !lidClosed;
    lidClosed = closed;
    if (closing) pauseCaptions();
}

void malimana_observe_power(void (*pause)(void)) {
    if (pauseCaptions) return;
    pauseCaptions = pause;
    [NSWorkspace.sharedWorkspace.notificationCenter addObserverForName:NSWorkspaceWillSleepNotification
        object:nil queue:nil usingBlock:^(NSNotification *notice) { (void)notice; pauseCaptions(); }];

    // A Mac connected to an external display can remain awake with its lid closed.
    io_service_t root = IOServiceGetMatchingService(MACH_PORT_NULL, IOServiceMatching("IOPMrootDomain"));
    if (!root) return;
    CFTypeRef state = IORegistryEntryCreateCFProperty(root, CFSTR("AppleClamshellState"), kCFAllocatorDefault, 0);
    if (state) {
        lidClosed = CFEqual(state, kCFBooleanTrue);
        CFRelease(state);
    }
    port = IONotificationPortCreate(MACH_PORT_NULL);
    if (port) {
        if (IOServiceAddInterestNotification(port, root, kIOGeneralInterest, lidChanged, NULL, &lidObserver) == KERN_SUCCESS) {
            IONotificationPortSetDispatchQueue(port, dispatch_get_main_queue());
        } else {
            IONotificationPortDestroy(port);
            port = NULL;
        }
    }
    IOObjectRelease(root);
}

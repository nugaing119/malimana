// Post in-process notifications only. The host Mac stays awake.
#import "../macos-live-power.m"
#include <assert.h>

static int pauses;
static void paused(void) { pauses++; }

int main(void) {
    @autoreleasepool {
        malimana_observe_power(paused);
        assert(lidObserver != IO_OBJECT_NULL);
        NSNotificationCenter *center = NSWorkspace.sharedWorkspace.notificationCenter;
        [center postNotificationName:NSWorkspaceWillSleepNotification object:nil];
        [center postNotificationName:NSWorkspaceDidWakeNotification object:nil];
        assert(pauses == 1);
        lidChanged(NULL, 0, kIOPMMessageClamshellStateChange, 0);
        lidChanged(NULL, 0, kIOPMMessageClamshellStateChange, (void *)kClamshellStateBit);
        lidChanged(NULL, 0, kIOPMMessageClamshellStateChange, (void *)(kClamshellStateBit | kClamshellSleepBit));
        assert(pauses == 2);
        lidChanged(NULL, 0, kIOPMMessageClamshellStateChange, 0);
        assert(pauses == 2);
        lidChanged(NULL, 0, kIOPMMessageClamshellStateChange, (void *)kClamshellStateBit);
        assert(pauses == 3);
    }
    return 0;
}

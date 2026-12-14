#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include <assert.h>
#include <stdbool.h>

extern bool malimana_caption_shortcuts_register(void);
extern void malimana_caption_shortcuts_unregister(void);

static unsigned seen[4];
void malimana_caption_shortcut(uint32_t action) {
    assert(action < 4);
    seen[action]++;
}

// Exercise the native Carbon dispatch path without sending input to any other app.
static OSStatus sendKey(UInt32 id) {
    EventRef event = NULL;
    EventHotKeyID key = { 'mlcp', id };
    assert(CreateEvent(NULL,kEventClassKeyboard,kEventHotKeyPressed,0,kEventAttributeNone,&event)==noErr);
    assert(SetEventParameter(event,kEventParamDirectObject,typeEventHotKeyID,sizeof(key),&key)==noErr);
    OSStatus status = SendEventToEventTarget(event,GetApplicationEventTarget());
    ReleaseEvent(event);
    return status;
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        // A conflict must not leave the first key captured.
        EventHotKeyRef other = NULL;
        EventHotKeyID owner = { 'test', 2 };
        UInt32 flags = controlKey | optionKey | cmdKey;
        assert(RegisterEventHotKey(kVK_ANSI_P, flags, owner, GetApplicationEventTarget(), 0, &other) == noErr);
        assert(!malimana_caption_shortcuts_register());
        UnregisterEventHotKey(other);
        assert(malimana_caption_shortcuts_register());
        for (unsigned key=0;key<4;key++) {
            assert(sendKey(key)==noErr);
            assert(seen[key]==1);
        }
        malimana_caption_shortcuts_unregister();
        sendKey(0);
        assert(seen[0]==1);
        assert(malimana_caption_shortcuts_register());
        malimana_caption_shortcuts_unregister();
        puts("global shortcut registration, dispatch and cleanup passed");
    }
}

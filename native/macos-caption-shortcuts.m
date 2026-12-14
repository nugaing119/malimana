#import <Carbon/Carbon.h>
#include <stdbool.h>
#include <stdint.h>

// Register only these combinations. We never observe general keyboard input.
extern void malimana_caption_shortcut(uint32_t action);
static const UInt32 shortcutID = 'mlcp';
static const UInt32 keys[] = {kVK_ANSI_C, kVK_ANSI_P, kVK_ANSI_M, kVK_ANSI_B};
enum { shortcutCount = sizeof(keys) / sizeof(keys[0]) };
static EventHotKeyRef shortcuts[shortcutCount];
static EventHandlerRef handler;

static OSStatus onShortcut(EventHandlerCallRef next, EventRef event, void *context) {
    (void)next;
    (void)context;
    EventHotKeyID key;
    if (GetEventParameter(event, kEventParamDirectObject, typeEventHotKeyID, NULL,
                          sizeof(key), NULL, &key) != noErr ||
        key.signature != shortcutID || key.id >= shortcutCount || !shortcuts[key.id]) return eventNotHandledErr;
    malimana_caption_shortcut(key.id);
    return noErr;
}

void malimana_caption_shortcuts_unregister(void) {
    for (unsigned i = 0; i < shortcutCount; i++) {
        if (shortcuts[i]) UnregisterEventHotKey(shortcuts[i]);
        shortcuts[i] = NULL;
    }
    if (handler) RemoveEventHandler(handler);
    handler = NULL;
}

bool malimana_caption_shortcuts_register(void) {
    if (handler) return true;
    const EventTypeSpec event = {kEventClassKeyboard, kEventHotKeyPressed};
    EventTargetRef target = GetApplicationEventTarget();
    if (InstallEventHandler(target, onShortcut, 1, &event, NULL, &handler) != noErr) return false;
    for (unsigned i = 0; i < shortcutCount; i++) {
        EventHotKeyID key = {shortcutID, i};
        if (RegisterEventHotKey(keys[i], controlKey | optionKey | cmdKey, key,
                                target, 0, &shortcuts[i]) != noErr) {
            malimana_caption_shortcuts_unregister();
            return false;
        }
    }
    return true;
}

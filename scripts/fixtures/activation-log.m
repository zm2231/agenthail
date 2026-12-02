#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include <sys/time.h>

static FILE *out;

static void note(NSString *what) {
    struct timeval now;
    gettimeofday(&now, NULL);
    fprintf(out, "@HIT %lld %s\n", (long long)now.tv_sec * 1000 + now.tv_usec / 1000, what.UTF8String);
    NSArray<NSString *> *stack = [NSThread callStackSymbols];
    for (NSUInteger i = 2; i < stack.count && i < 18; i++) {
        fprintf(out, "    %s\n", stack[i].UTF8String);
    }
    fflush(out);
}

static void (*activateIgnoring)(id, SEL, BOOL);
static void hookActivateIgnoring(id app, SEL sel, BOOL flag) {
    note([NSString stringWithFormat:@"activateIgnoringOtherApps:%@", flag ? @"YES" : @"NO"]);
    activateIgnoring(app, sel, flag);
}
static void (*activate)(id, SEL);
static void hookActivate(id app, SEL sel) {
    note(@"activate");
    activate(app, sel);
}
static BOOL (*setPolicy)(id, SEL, NSInteger);
static BOOL hookSetPolicy(id app, SEL sel, NSInteger policy) {
    note([NSString stringWithFormat:@"setActivationPolicy:%ld", (long)policy]);
    return setPolicy(app, sel, policy);
}
static void (*hide)(id, SEL, id);
static void hookHide(id app, SEL sel, id sender) {
    note(@"hide:");
    hide(app, sel, sender);
}
static void (*unhide)(id, SEL, id);
static void hookUnhide(id app, SEL sel, id sender) {
    note(@"unhide:");
    unhide(app, sel, sender);
}
static void (*unhideQuietly)(id, SEL);
static void hookUnhideQuietly(id app, SEL sel) {
    note(@"unhideWithoutActivation");
    unhideQuietly(app, sel);
}
static void (*makeKeyAndOrderFront)(id, SEL, id);
static void hookMakeKeyAndOrderFront(id window, SEL sel, id sender) {
    note(@"makeKeyAndOrderFront:");
    makeKeyAndOrderFront(window, sel, sender);
}
static void (*orderFrontRegardless)(id, SEL);
static void hookOrderFrontRegardless(id window, SEL sel) {
    note(@"orderFrontRegardless");
    orderFrontRegardless(window, sel);
}
static BOOL (*activateRunning)(id, SEL, NSUInteger);
static BOOL hookActivateRunning(id app, SEL sel, NSUInteger options) {
    note([NSString stringWithFormat:@"NSRunningApplication activateWithOptions:%lu", (unsigned long)options]);
    return activateRunning(app, sel, options);
}

static void replace(Class cls, SEL sel, IMP hook, IMP *original) {
    Method method = class_getInstanceMethod(cls, sel);
    if (method) {
        *original = method_setImplementation(method, hook);
    }
}

__attribute__((constructor)) static void start(void) {
    const char *path = getenv("AGENTHAIL_ACTIVATION_LOG");
    if (!path || !(out = fopen(path, "a"))) {
        return;
    }
    replace([NSApplication class], @selector(activateIgnoringOtherApps:), (IMP)hookActivateIgnoring, (IMP *)&activateIgnoring);
    replace([NSApplication class], @selector(activate), (IMP)hookActivate, (IMP *)&activate);
    replace([NSApplication class], @selector(setActivationPolicy:), (IMP)hookSetPolicy, (IMP *)&setPolicy);
    replace([NSApplication class], @selector(hide:), (IMP)hookHide, (IMP *)&hide);
    replace([NSApplication class], @selector(unhide:), (IMP)hookUnhide, (IMP *)&unhide);
    replace([NSApplication class], @selector(unhideWithoutActivation), (IMP)hookUnhideQuietly, (IMP *)&unhideQuietly);
    replace([NSWindow class], @selector(makeKeyAndOrderFront:), (IMP)hookMakeKeyAndOrderFront, (IMP *)&makeKeyAndOrderFront);
    replace([NSWindow class], @selector(orderFrontRegardless), (IMP)hookOrderFrontRegardless, (IMP *)&orderFrontRegardless);
    replace([NSRunningApplication class], @selector(activateWithOptions:), (IMP)hookActivateRunning, (IMP *)&activateRunning);
    NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
    [center addObserverForName:NSApplicationDidBecomeActiveNotification object:nil queue:nil usingBlock:^(NSNotification *n) {
        note(@"became active");
    }];
    [center addObserverForName:NSApplicationDidResignActiveNotification object:nil queue:nil usingBlock:^(NSNotification *n) {
        note(@"resigned active");
    }];
    [center addObserverForName:NSApplicationDidFinishLaunchingNotification object:nil queue:nil usingBlock:^(NSNotification *n) {
        note(@"finished launching");
    }];
}

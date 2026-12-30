// A window that changes with every refresh of the display it is on, for stream.py. It goes to a stream's virtual
// display once there is one, and never takes the keyboard.
#import <AppKit/AppKit.h>
#import <CoreAudio/CoreAudio.h>
#import <QuartzCore/QuartzCore.h>

@interface Motion : NSObject
@end
@implementation Motion {
    NSWindow *_window;
    CALayer *_bar;
    CADisplayLink *_link;
    unsigned _count;
}
- (void)place {
    [_link invalidate];
    NSScreen *screen = NSScreen.screens.lastObject;
    for (NSScreen *each in NSScreen.screens)
        if ([each.localizedName isEqualToString:@"Rubylight"]) screen = each;
    if (!screen) return;
    if (!_window) {
        _window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 640, 360) styleMask:NSWindowStyleMaskBorderless
                                                backing:NSBackingStoreBuffered defer:NO];
        _window.releasedWhenClosed = NO;
        _window.level = NSFloatingWindowLevel;
        _window.ignoresMouseEvents = YES;
        _window.contentView.wantsLayer = YES;
        _window.contentView.layer.backgroundColor = NSColor.darkGrayColor.CGColor;
        _bar = [CALayer layer];
        _bar.backgroundColor = NSColor.systemYellowColor.CGColor;
        [_window.contentView.layer addSublayer:_bar];
    }
    NSRect at = screen.visibleFrame;
    [_window setFrameOrigin:NSMakePoint(NSMidX(at) - 320, NSMidY(at) - 180)];
    [_window orderFrontRegardless];
    _link = [screen displayLinkWithTarget:self selector:@selector(tick:)];
    [_link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
}
- (void)tick:(CADisplayLink *)link {
    [CATransaction begin];
    [CATransaction setDisableActions:YES];
    _bar.frame = CGRectMake((_count++ * 8) % 600, 0, 40, 360);
    [CATransaction commit];
}
@end

// IDs and geometry only. Do not copy the owner's device or display names into test logs.
static int state(void) {
    for (NSScreen *screen in NSScreen.screens)
        printf("%u %s %.2f\n", [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue],
               NSStringFromRect(screen.frame).UTF8String, screen.backingScaleFactor);
    AudioObjectPropertyAddress addr = { kAudioHardwarePropertyDefaultOutputDevice, kAudioObjectPropertyScopeGlobal, 0 };
    AudioDeviceID output = 0;
    UInt32 size = sizeof(output), mute = 0;
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &addr, 0, NULL, &size, &output)) return 1;
    addr.mSelector = kAudioDevicePropertyMute;
    addr.mScope = kAudioDevicePropertyScopeOutput;
    if (AudioObjectHasProperty(output, &addr) && AudioObjectGetPropertyData(output, &addr, 0, NULL, &size, &mute)) return 1;
    printf("%u %u\n", output, mute);
    return 0;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        NSApp.activationPolicy = NSApplicationActivationPolicyAccessory;
        if (argc == 2 && !strcmp(argv[1], "--state")) return state();
        Motion *motion = [Motion new];
        [motion place];
        [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidChangeScreenParametersNotification object:nil
                                                         queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { [motion place]; }];
        [NSApp run];
    }
}

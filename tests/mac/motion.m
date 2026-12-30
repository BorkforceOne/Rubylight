// A window that changes with every refresh of the display it is on, for stream.py. It goes to a stream's virtual
// display once there is one, and never takes the keyboard.
#import <AppKit/AppKit.h>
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

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        NSApp.activationPolicy = NSApplicationActivationPolicyAccessory;
        Motion *motion = [Motion new];
        [motion place];
        [NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidChangeScreenParametersNotification object:nil
                                                         queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { [motion place]; }];
        [NSApp run];
    }
}

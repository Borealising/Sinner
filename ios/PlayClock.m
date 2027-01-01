#import "PlayClock.h"
#include <math.h>

static NSString * const totalKey=@"sinnerPlaySeconds";

@implementation SinnerPlayClock {
    NSUserDefaults *_defaults;
    NSTimeInterval _previous, _base, _lastWrite;
    BOOL _running;
}

- (instancetype)initWithDefaults:(NSUserDefaults *)defaults {
    if (!(self=[super init])) return nil;
    _defaults=defaults;
    id saved=[defaults objectForKey:totalKey];
    if ([saved isKindOfClass:NSNumber.class]) {
        double t=[saved doubleValue];
        if (isfinite(t) && t>=0 && t<1e10) _base=t;
    }
    return self;
}

- (NSTimeInterval)total { return _base+_session; }

- (void)tick:(NSTimeInterval)now playing:(BOOL)playing {
    if (!isfinite(now) || now<0) { _running=NO; return; }
    if (_running) {
        // A suspended scene may miss a notification. Never count a gap
        // between frames as time played, even after a system clock change.
        NSTimeInterval elapsed=now-_previous;
        if (elapsed>0 && elapsed<=2) _session+=elapsed;
    }
    _running=playing;
    _previous=now;
    if (_session>_lastWrite && (!playing || _session-_lastWrite>=30)) {
        [_defaults setDouble:self.total forKey:totalKey];
        _lastWrite=_session;
    }
}

static NSString *duration(NSTimeInterval seconds) {
    long long t=(long long)seconds;
    return [NSString stringWithFormat:@"%lld:%02lld:%02lld",t/3600,t/60%60,t%60];
}
- (NSString *)summary {
    return [NSString stringWithFormat:@"Session %@  ·  Total %@",duration(self.session),duration(self.total)];
}
@end

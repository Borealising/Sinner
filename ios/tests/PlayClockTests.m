#import "PlayClock.h"

int main(void) {
    @autoreleasepool {
        NSString *suite=NSUUID.UUID.UUIDString;
        NSUserDefaults *d=[[NSUserDefaults alloc] initWithSuiteName:suite];
        SinnerPlayClock *clock=[[SinnerPlayClock alloc] initWithDefaults:d];
        assert(clock.total==0 && clock.session==0);
        [clock tick:3 playing:NO];     // importer
        [clock tick:60 playing:YES];
        for (int i=1;i<=240;i++) [clock tick:60+i/8.0 playing:YES];
        assert(clock.session==30 && [d doubleForKey:@"sinnerPlaySeconds"]==30);
        [clock tick:90.5 playing:NO];  // Glass
        [clock tick:95 playing:NO];
        [clock tick:102 playing:YES];
        [clock tick:102.5 playing:YES];
        [clock tick:205 playing:YES];  // system suspension
        [clock tick:204 playing:YES];  // reversed clock
        [clock tick:205 playing:NO];
        assert(clock.session==32 && clock.total==32);
        assert([[clock summary] isEqual:@"Session 0:00:32  ·  Total 0:00:32"]);
        clock=[[SinnerPlayClock alloc] initWithDefaults:d];
        assert(clock.total==32 && clock.session==0);
        [clock tick:10 playing:YES];
        for (int i=1;i<=120;i++) [clock tick:10+i/120.0 playing:YES];
        [clock tick:11 playing:NO];
        assert(clock.session==1 && clock.total==33);
        [d setDouble:360099 forKey:@"sinnerPlaySeconds"];
        clock=[[SinnerPlayClock alloc] initWithDefaults:d];
        assert([[clock summary] hasSuffix:@"100:01:39"]);
        [d setObject:@"bad" forKey:@"sinnerPlaySeconds"];
        assert([[SinnerPlayClock alloc] initWithDefaults:d].total==0);
        [d removePersistentDomainForName:suite];
        puts("Playtime tests passed for pause, resume, suspension, persistence and high refresh.");
    }
}

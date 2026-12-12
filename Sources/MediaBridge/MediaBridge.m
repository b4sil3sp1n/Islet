// Islet media bridge: reports what the system "Now Playing" shows (any app: browsers
// playing YouTube or Deezer, Deezer, VLC, Podcasts…) and forwards playback commands.
//
// Since macOS 15.4, the private MediaRemote framework only answers to Apple-signed
// processes. Islet therefore loads this library into the system's own `/usr/bin/perl`
// (see NowPlayingBridge.swift), the approach used by the open-source mediaremote-adapter.
// The library has no other purpose: it only reads Now Playing and sends play / pause /
// next / previous / seek, talking to Islet through the process's stdin and stdout.
//
// Protocol (one JSON object or command per line):
//   stdout  {"bundle": "...", "parent": "...", "pid": 123, "title": "...", "artist": "...",
//            "album": "...", "duration": 180.0, "elapsed": 12.5, "rate": 1, "timestamp": 1.7e9,
//            "playing": true, "artworkID": "...", "artwork": "<base64, only when it changed>"}
//           {"empty": true} when nothing plays.
//   stdin   toggle | play | pause | next | previous | seek <seconds>
// The bridge exits as soon as stdin closes (Islet quit or crashed): it never lingers.

#import <Foundation/Foundation.h>
#include <dlfcn.h>
#include <stdio.h>
#include <unistd.h>

typedef void (*MRRegister)(dispatch_queue_t);
typedef void (*MRGetInfo)(dispatch_queue_t, void (^)(NSDictionary *));
typedef void (*MRGetIsPlaying)(dispatch_queue_t, void (^)(Boolean));
typedef void (*MRGetPID)(dispatch_queue_t, void (^)(int));
typedef void (*MRGetClient)(dispatch_queue_t, void (^)(id));
typedef NSString *(*MRClientString)(id);
typedef Boolean (*MRSendCommand)(int, NSDictionary *);
typedef void (*MRSetElapsed)(double);

static MRRegister mrRegister;
static MRGetInfo mrGetInfo;
static MRGetIsPlaying mrGetIsPlaying;
static MRGetPID mrGetPID;
static MRGetClient mrGetClient;
static MRClientString mrClientBundle;
static MRClientString mrClientParent;
static MRSendCommand mrSend;
static MRSetElapsed mrSetElapsed;

static dispatch_queue_t queue;
static NSString *lastArtworkKey;
static NSString *lastLine;
static BOOL refreshScheduled;

static void emit(NSDictionary *object) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:object options:0 error:nil];
    if (!data) return;
    NSString *line = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    if ([line isEqualToString:lastLine]) return;
    lastLine = line;
    fprintf(stdout, "%s\n", line.UTF8String);
    fflush(stdout);
}

static id stringValue(id value) {
    return [value isKindOfClass:[NSString class]] ? value : @"";
}

static id numberValue(id value) {
    return [value isKindOfClass:[NSNumber class]] ? value : @0;
}

static void refresh(void) {
    mrGetInfo(queue, ^(NSDictionary *info) {
        if (info.count == 0) {
            lastArtworkKey = nil;
            emit(@{@"empty": @YES});
            return;
        }
        mrGetIsPlaying(queue, ^(Boolean playing) {
            void (^finish)(NSString *, NSString *, int) = ^(NSString *bundle, NSString *parent, int pid) {
                NSMutableDictionary *out = [NSMutableDictionary dictionary];
                out[@"bundle"] = bundle ?: @"";
                out[@"parent"] = parent ?: @"";
                out[@"pid"] = @(pid);
                out[@"title"] = stringValue(info[@"kMRMediaRemoteNowPlayingInfoTitle"]);
                out[@"artist"] = stringValue(info[@"kMRMediaRemoteNowPlayingInfoArtist"]);
                out[@"album"] = stringValue(info[@"kMRMediaRemoteNowPlayingInfoAlbum"]);
                out[@"duration"] = numberValue(info[@"kMRMediaRemoteNowPlayingInfoDuration"]);
                out[@"elapsed"] = numberValue(info[@"kMRMediaRemoteNowPlayingInfoElapsedTime"]);
                out[@"rate"] = numberValue(info[@"kMRMediaRemoteNowPlayingInfoPlaybackRate"]);
                NSDate *timestamp = info[@"kMRMediaRemoteNowPlayingInfoTimestamp"];
                out[@"timestamp"] = @([timestamp isKindOfClass:[NSDate class]] ? timestamp.timeIntervalSince1970
                                                                                  : [NSDate date].timeIntervalSince1970);
                out[@"playing"] = @(playing ? YES : NO);

                NSData *artwork = info[@"kMRMediaRemoteNowPlayingInfoArtworkData"];
                if (![artwork isKindOfClass:[NSData class]]) artwork = nil;
                id identifier = info[@"kMRMediaRemoteNowPlayingInfoArtworkIdentifier"];
                NSString *key = artwork == nil ? @"" : [NSString stringWithFormat:@"%@|%@|%lu|%@", out[@"title"], identifier ?: @"",
                                                        (unsigned long)artwork.length, bundle ?: @""];
                out[@"artworkID"] = key;
                // The picture only travels when it changes (it is the bulk of a message).
                if (artwork && ![key isEqualToString:lastArtworkKey] && artwork.length < 8 * 1024 * 1024) {
                    out[@"artwork"] = [artwork base64EncodedStringWithOptions:0];
                    lastLine = nil;
                }
                lastArtworkKey = key;
                emit(out);
            };
            if (mrGetClient && mrClientBundle) {
                mrGetClient(queue, ^(id client) {
                    NSString *bundle = client ? mrClientBundle(client) : nil;
                    NSString *parent = (client && mrClientParent) ? mrClientParent(client) : nil;
                    if (mrGetPID) {
                        mrGetPID(queue, ^(int pid) { finish(bundle, parent, pid); });
                    } else {
                        finish(bundle, parent, 0);
                    }
                });
            } else if (mrGetPID) {
                mrGetPID(queue, ^(int pid) { finish(nil, nil, pid); });
            } else {
                finish(nil, nil, 0);
            }
        });
    });
}

/// Bursts of notifications (a track change sends several) produce a single message.
static void scheduleRefresh(void) {
    dispatch_async(queue, ^{
        if (refreshScheduled) return;
        refreshScheduled = YES;
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 60 * NSEC_PER_MSEC), queue, ^{
            refreshScheduled = NO;
            refresh();
        });
    });
}

static void handleCommand(NSString *line) {
    NSArray<NSString *> *parts = [line componentsSeparatedByString:@" "];
    NSString *name = parts.firstObject;
    // MediaRemote command codes: play 0, pause 1, toggle 2, next 4, previous 5.
    if ([name isEqualToString:@"toggle"]) mrSend(2, nil);
    else if ([name isEqualToString:@"play"]) mrSend(0, nil);
    else if ([name isEqualToString:@"pause"]) mrSend(1, nil);
    else if ([name isEqualToString:@"next"]) mrSend(4, nil);
    else if ([name isEqualToString:@"previous"]) mrSend(5, nil);
    else if ([name isEqualToString:@"seek"] && parts.count > 1 && mrSetElapsed) {
        double seconds = parts[1].doubleValue;
        if (seconds >= 0 && seconds < 360000) mrSetElapsed(seconds);
    } else if ([name isEqualToString:@"refresh"]) {
        lastLine = nil;
        lastArtworkKey = nil;
    }
    scheduleRefresh();
}

/// Entry point, called by perl as an XSUB (its two arguments are ignored).
void islet_media_bridge(void *unusedInterpreter, void *unusedCV) {
    (void)unusedInterpreter;
    (void)unusedCV;
    @autoreleasepool {
        void *handle = dlopen("/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_NOW);
        if (!handle) { fprintf(stdout, "{\"error\":\"framework\"}\n"); fflush(stdout); exit(2); }
        mrRegister = (MRRegister)dlsym(handle, "MRMediaRemoteRegisterForNowPlayingNotifications");
        mrGetInfo = (MRGetInfo)dlsym(handle, "MRMediaRemoteGetNowPlayingInfo");
        mrGetIsPlaying = (MRGetIsPlaying)dlsym(handle, "MRMediaRemoteGetNowPlayingApplicationIsPlaying");
        mrGetPID = (MRGetPID)dlsym(handle, "MRMediaRemoteGetNowPlayingApplicationPID");
        mrGetClient = (MRGetClient)dlsym(handle, "MRMediaRemoteGetNowPlayingClient");
        mrClientBundle = (MRClientString)dlsym(handle, "MRNowPlayingClientGetBundleIdentifier");
        mrClientParent = (MRClientString)dlsym(handle, "MRNowPlayingClientGetParentAppBundleIdentifier");
        mrSend = (MRSendCommand)dlsym(handle, "MRMediaRemoteSendCommand");
        mrSetElapsed = (MRSetElapsed)dlsym(handle, "MRMediaRemoteSetElapsedTime");
        if (!mrRegister || !mrGetInfo || !mrGetIsPlaying || !mrSend) {
            fprintf(stdout, "{\"error\":\"symbols\"}\n");
            fflush(stdout);
            exit(2);
        }

        queue = dispatch_queue_create("islet.media-bridge", DISPATCH_QUEUE_SERIAL);
        mrRegister(queue);
        NSNotificationCenter *center = [NSNotificationCenter defaultCenter];
        for (NSString *name in @[@"kMRMediaRemoteNowPlayingInfoDidChangeNotification",
                                 @"kMRMediaRemoteNowPlayingApplicationIsPlayingDidChangeNotification",
                                 @"kMRMediaRemoteNowPlayingApplicationDidChangeNotification",
                                 @"kMRMediaRemoteNowPlayingApplicationClientStateDidChange"]) {
            [center addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *note) {
                (void)note;
                scheduleRefresh();
            }];
        }
        scheduleRefresh();

        // Commands from Islet; end of input means Islet is gone.
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_UTILITY, 0), ^{
            char buffer[256];
            while (fgets(buffer, sizeof buffer, stdin)) {
                NSString *line = [[NSString stringWithUTF8String:buffer]
                    stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
                if (line.length == 0) continue;
                dispatch_async(queue, ^{ handleCommand(line); });
            }
            exit(0);
        });
        CFRunLoopRun();
    }
}

#import <UIKit/UIKit.h>
#import "MuxSpatialVideoFrames.h"

static NSString *const key = @"panorama";
static BOOL finished;

static void finish(NSString *message) {
  if (finished) return;
  finished = YES;
  NSLog(@"%@", message);
  NSString *path = [NSHomeDirectory() stringByAppendingPathComponent:@"Documents/result.txt"];
  [[message stringByAppendingString:@"\n"] writeToFile:path atomically:YES
                                            encoding:NSUTF8StringEncoding error:nil];
}

// The fixture's gold marker travels rightward along the equator, crossing the
// rear seam at 6s. Check decoded pixels without relying on a fixed frame rate.
static int markerX(CVPixelBufferRef frame) {
  if (CVPixelBufferGetPlaneCount(frame) != 2 ||
      CVPixelBufferLockBaseAddress(frame, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess)
    return -1;
  const uint8_t *luma = CVPixelBufferGetBaseAddressOfPlane(frame, 0);
  const uint8_t *chroma = CVPixelBufferGetBaseAddressOfPlane(frame, 1);
  int sum = 0, hits = 0;
  for (int y = 154; y < 166; y++) {
    const uint8_t *row = luma + y * CVPixelBufferGetBytesPerRowOfPlane(frame, 0);
    const uint8_t *uv = chroma + (y / 2) * CVPixelBufferGetBytesPerRowOfPlane(frame, 1);
    for (int x = 0; x < 640; x += 2) {
      if (row[x] > 150 && uv[x] < 100 && uv[x + 1] > 130) {
        hits++;
        sum += x;
      }
    }
  }
  CVPixelBufferUnlockBaseAddress(frame, kCVPixelBufferLock_ReadOnly);
  return hits ? sum / hits : -1;
}

@interface Sink : NSObject
@property NSInteger count;
@property int marker;
@end

@implementation Sink
- (void)consumePixelBuffer:(CVPixelBufferRef)frame rotationDegrees:(NSInteger)degrees
                  mirrored:(BOOL)mirrored {
  if (degrees || mirrored || CVPixelBufferGetWidth(frame) != 640 ||
      CVPixelBufferGetHeight(frame) != 320) {
    finish(@"FAIL frame dimensions or orientation");
    return;
  }
  self.marker = markerX(frame);
  self.count++;
}
@end

@interface SmokeScene : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@property(nonatomic, strong) AVPlayer *player;
@property(nonatomic, strong) Sink *original;
@property(nonatomic, strong) Sink *replacement;
@property(nonatomic) BOOL attached;
@property(nonatomic) NSInteger oldCount;
@property(nonatomic) BOOL seekComplete;
@end

@implementation SmokeScene
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)options {
  self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
  self.window.rootViewController = [UIViewController new];
  [self.window makeKeyAndVisible];
}

- (void)sceneDidBecomeActive:(UIScene *)scene {
  if (self.player) return;
  NSURL *url = [NSBundle.mainBundle URLForResource:@"panorama" withExtension:@"mp4"];
  AVPlayerItem *item = [AVPlayerItem playerItemWithURL:url];
  self.player = [AVPlayer playerWithPlayerItem:item];
  self.player.muted = YES;
  self.original = [Sink new];
  self.replacement = [Sink new];
  [MuxSpatialVideoFrames provideVideoFramesForSourceKey:key consumer:self.original width:640 height:320];
  [MuxSpatialVideoFrames attachItem:item sourceKey:key onSurfaceChange:^(BOOL attached) {
    self.attached = attached;
  }];
  if (!self.attached) return finish(@"FAIL initial attach");
  [self.player play];
  [NSTimer scheduledTimerWithTimeInterval:0.05 repeats:YES block:^(NSTimer *timer) {
    if (finished) [timer invalidate];
    else [self poll];
  }];
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 40 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
    finish([NSString stringWithFormat:@"FAIL playback timeout at %.2fs, frames %ld/%ld, marker %d/%d",
            CMTimeGetSeconds(self.player.currentTime), (long)self.original.count,
            (long)self.replacement.count, self.original.marker, self.replacement.marker]);
  });
}

- (void)poll {
  AVPlayerItem *item = self.player.currentItem;
  if (item.status == AVPlayerItemStatusFailed)
    return finish([NSString stringWithFormat:@"FAIL %@", item.error]);
  double time = CMTimeGetSeconds(item.currentTime);
  if (!self.oldCount) {
    if (!(time > 0.4 && time < 4 && self.original.count >= 3 &&
          self.original.marker > 330 && self.original.marker < 550)) return;
    [self.player pause];
    self.oldCount = self.original.count;
    [MuxSpatialVideoFrames revokeVideoFramesForSourceKey:key consumer:self.original];
    if (self.attached) return finish(@"FAIL consumer still attached");
    [MuxSpatialVideoFrames provideVideoFramesForSourceKey:key consumer:self.replacement width:640 height:320];
    if (!self.attached || self.replacement.count != 1 ||
        self.original.marker != self.replacement.marker)
      return finish(@"FAIL paused frame was not handed to replacement");
    [self.player seekToTime:CMTimeMake(13, 2) toleranceBefore:kCMTimeZero toleranceAfter:kCMTimeZero
          completionHandler:^(BOOL completed) {
      dispatch_async(dispatch_get_main_queue(), ^{
        if (!completed) return finish(@"FAIL seek cancelled");
        self.seekComplete = YES;
        [self.player play];
      });
    }];
  } else if (self.seekComplete && time > 6.7 && time < 10 &&
             self.replacement.count >= 4 && self.replacement.marker >= 14 &&
             self.replacement.marker < 220) {
    if (self.original.count != self.oldCount || ![MuxSpatialVideoFrames hasFrameForSourceKey:key])
      return finish(@"FAIL stale consumer or missing frame");
    [self.player pause];
    [MuxSpatialVideoFrames detachItem:item sourceKey:key];
    if (self.attached || item.outputs.count || [MuxSpatialVideoFrames hasFrameForSourceKey:key])
      return finish(@"FAIL retained output or frame after detach");
    [MuxSpatialVideoFrames revokeVideoFramesForSourceKey:key consumer:self.replacement];
    [self.player replaceCurrentItemWithPlayerItem:nil];
    finish([NSString stringWithFormat:@"PASS iOS 640x320, %ld/%ld frames, marker x=%d then x=%d after seek, disposed",
            (long)self.oldCount, (long)self.replacement.count, self.original.marker, self.replacement.marker]);
  }
}
@end

@interface SmokeApp : UIResponder <UIApplicationDelegate>
@end
@implementation SmokeApp
@end

int main(int argc, char *argv[]) {
  @autoreleasepool {
    return UIApplicationMain(argc, argv, nil, NSStringFromClass(SmokeApp.class));
  }
}

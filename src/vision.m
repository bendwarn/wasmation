#import <Foundation/Foundation.h>
#import <Vision/Vision.h>

// Return normalized coordinates only. The Rust host owns the image and output.
int automation_anchor(const uint8_t *bytes, size_t length, const char *label,
                      double *x, double *y) {
    @autoreleasepool {
        @try {
            NSString *needle = [NSString stringWithUTF8String:label];
            NSData *data = [NSData dataWithBytes:bytes length:length];
            VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithData:data options:@{}];
            VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
            request.recognitionLevel = VNRequestTextRecognitionLevelAccurate;
            request.usesLanguageCorrection = NO;
            request.recognitionLanguages = @[@"zh-Hant", @"en-US"];
            NSError *error = nil;
            if (![handler performRequests:@[request] error:&error]) {
                return -1;
            }
            BOOL found = NO;
            for (VNRecognizedTextObservation *obs in request.results) {
                NSString *text = [obs topCandidates:1].firstObject.string;
                if (![text containsString:needle]) continue;
                const double centerY = 1.0 - CGRectGetMidY(obs.boundingBox);
                if (!found || centerY < *y) {
                    *x = CGRectGetMidX(obs.boundingBox);
                    *y = centerY;
                    found = YES;
                }
            }
            return found ? 1 : 0;
        } @catch (NSException *exception) {
            return -1;
        }
    }
}

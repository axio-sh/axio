#import <AppKit/AppKit.h>

static NSColor *ink(int rgb) {
    return [NSColor colorWithSRGBRed:((rgb>>16)&255)/255.0 green:((rgb>>8)&255)/255.0 blue:(rgb&255)/255.0 alpha:1];
}

static void facet(int color, NSPoint a, NSPoint b, NSPoint c, NSPoint d) {
    NSBezierPath *p = [NSBezierPath bezierPath];
    [p moveToPoint:a];
    [p lineToPoint:b];
    [p lineToPoint:c];
    [p lineToPoint:d];
    [p closePath];
    [ink(color) setFill];
    [p fill];
}

int main(int argc, const char **argv) {
    const int sizes[]={16,32,128,256,512};
    for (int i=0;i<5;i++) for(int scale=1;scale<=2;scale++) @autoreleasepool {
        int d=sizes[i]*scale;
        NSBitmapImageRep *rep=[[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:d
            pixelsHigh:d bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO
            colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
        [NSGraphicsContext saveGraphicsState];
        NSGraphicsContext.currentContext=[NSGraphicsContext graphicsContextWithBitmapImageRep:rep];
        NSAffineTransform *t=[NSAffineTransform transform];
        [t scaleBy:d/64.0];
        [t concat];
        NSBezierPath *base=[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(6,6,52,52) xRadius:12 yRadius:12];
        NSGradient *g=[[NSGradient alloc] initWithStartingColor:ink(0x203f91) endingColor:ink(0x0b0f1d)];
        [g drawInBezierPath:base angle:-60];
        [ink(0x34539b) setStroke];
        base.lineWidth=.55;
        [base stroke];
        facet(0xcfe4ff,NSMakePoint(12,18),NSMakePoint(28,47),NSMakePoint(36,47),NSMakePoint(20,18));
        facet(0x5486ff,NSMakePoint(28,47),NSMakePoint(36,47),NSMakePoint(52,18),NSMakePoint(44,18));
        facet(0x8ab5ff,NSMakePoint(24,18),NSMakePoint(32,33),NSMakePoint(40,18),NSMakePoint(32,20));
        [NSGraphicsContext restoreGraphicsState];
        NSString *name=[NSString stringWithFormat:@"%s/icon_%dx%d%@.png",argv[1],sizes[i],sizes[i],scale==2?@"@2x":@""];
        if (![[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:name atomically:YES]) return 1;
    }
    return 0;
}

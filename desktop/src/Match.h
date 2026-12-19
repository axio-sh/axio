#pragma once
#import <AppKit/AppKit.h>

// Find and Replace must agree about case, canonical equivalents and partial
// graphemes. All offsets refer to the original string, never replacement text.
static inline NSRange nextMatch(NSString *source, NSString *query, NSUInteger at) {
    while (at<source.length && query.length) {
        NSRange hit=[source rangeOfString:query options:NSCaseInsensitiveSearch range:NSMakeRange(at,source.length-at)];
        if (hit.location==NSNotFound || !hit.length) break;
        NSRange whole=[source rangeOfComposedCharacterSequencesForRange:hit];
        if (NSEqualRanges(whole,hit)) return hit;
        at=NSMaxRange(whole);
    }
    return NSMakeRange(NSNotFound,0);
}

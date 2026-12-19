#import <AppKit/AppKit.h>

// Remember a character on the first visible line, since a pixel offset
// no longer identifies the same paragraph after text wraps again.
typedef struct {
    NSUInteger character;
    CGFloat offset;
} AxioReadingPosition;

static AxioReadingPosition readingPosition(NSTextView *view) {
    CGFloat y=view.enclosingScrollView.contentView.bounds.origin.y;
    if (y<=0 || !view.string.length) return (AxioReadingPosition){0,0};
    NSLayoutManager *layout=view.layoutManager;
    NSPoint start=NSMakePoint(0,MAX(0,y-view.textContainerOrigin.y));
    NSUInteger i=[layout glyphIndexForPoint:start inTextContainer:view.textContainer];
    if (i>=layout.numberOfGlyphs) return (AxioReadingPosition){0,0};
    NSRect line=[layout lineFragmentRectForGlyphAtIndex:i effectiveRange:NULL];
    return (AxioReadingPosition){[layout characterIndexForGlyphAtIndex:i],
        y-view.textContainerOrigin.y-line.origin.y};
}

static void restoreReadingPosition(NSTextView *view,AxioReadingPosition at) {
    NSLayoutManager *layout=view.layoutManager;
    [layout ensureLayoutForTextContainer:view.textContainer];
    [view sizeToFit];
    CGFloat y=0;
    if (at.character<view.string.length && (at.character || at.offset)) {
        NSUInteger i=[layout glyphIndexForCharacterAtIndex:at.character];
        NSRect line=[layout lineFragmentRectForGlyphAtIndex:i effectiveRange:NULL];
        y=NSMinY(line)+view.textContainerOrigin.y+at.offset;
    }
    [view scrollPoint:NSMakePoint(0,MAX(0,y))];
}

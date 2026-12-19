#import "Match.h"
#import "TextScale.h"

extern void axio_text_changed(void *context, bool edited);

// The undo stack and scroll position of one buffer while another is shown.
@interface AxioHistory : NSObject
@property(nonatomic) NSUndoManager *manager;
@property(nonatomic, copy) NSString *text;
@property(nonatomic) NSPoint scroll;
@end
@implementation AxioHistory
@end

@interface AxioTextView : NSTextView
@property(nonatomic) void *context;
@property(nonatomic) CGFloat textScale;
@property(nonatomic) BOOL draft;
@property(nonatomic) BOOL agent;
@property(nonatomic) uint64_t stamp;
@property(nonatomic) uint64_t revision;
@property(nonatomic) uint64_t columnStamp;
@property(nonatomic) NSUInteger column;
@property(nonatomic) BOOL field;
@property(nonatomic, readonly) NSData *lineStarts;
@property(nonatomic, copy) NSData *reviewMarks;
@property(nonatomic, copy) NSArray<NSString *> *prompts;
@end

@implementation AxioTextView {
    NSUndoManager *_history;
    NSMutableDictionary<NSString *, AxioHistory *> *_histories;
    NSMutableArray<NSString *> *_recent;
    NSString *_key;
    NSUInteger _distance;
    uint64_t _recallStamp;
    NSData *_starts;

}
- (NSUndoManager *)undoManager {
    // Each editor needs its own history even when the views share a window.
    if (!_history) _history=[[NSUndoManager alloc] init];
    return _history;
}
- (void)undo:(id)sender {
    if (self.editable && self.undoManager.canUndo) [self.undoManager undo];
}
- (void)redo:(id)sender {
    if (self.editable && self.undoManager.canRedo) [self.undoManager redo];
}
// Remember the buffer being replaced, then load the next one into a
// throwaway stack so nothing done while loading is recorded as an edit.
- (void)setAside {
    _stamp++;
    _revision++;
    _prompts=nil;
    _reviewMarks=nil;
    _starts=nil;
    _distance=0;
    [self breakUndoCoalescing];
    if (_key) {
        AxioHistory *saved=_histories[_key];
        saved.text=self.string;
        saved.scroll=self.enclosingScrollView.contentView.bounds.origin;
    }
    _key=nil;
    _history=[[NSUndoManager alloc] init];
}
// Undo records edits to one exact text. Reuse a buffer's stack only when
// that text is back unchanged, since it would corrupt any other text.
- (BOOL)resume:(NSString *)key {
    if (!key.length) return NO;
    if (!_histories) {
        _histories=[NSMutableDictionary dictionary];
        _recent=[NSMutableArray array];
    }
    AxioHistory *saved=_histories[key];
    BOOL same=saved && [saved.text isEqualToString:self.string];
    if (!same) {
        saved=[[AxioHistory alloc] init];
        saved.manager=_history;
        _histories[key]=saved;
    }
    _history=saved.manager;
    _key=key;
    [_recent removeObject:key];
    [_recent addObject:key];
    while (_recent.count>64) {
        [_histories removeObjectForKey:_recent.firstObject];
        [_recent removeObjectAtIndex:0];
    }
    if (same) [self scrollPoint:saved.scroll];
    return same;
}
- (void)forget:(NSString *)key {
    [_histories removeObjectForKey:key];
    [_recent removeObject:key];
    if ([key isEqualToString:_key]) {
        [self breakUndoCoalescing];
        _history=[[NSUndoManager alloc] init];
        [self resume:key];
    }
}
- (void)setFrameSize:(NSSize)size {
    CGFloat width=self.frame.size.width;
    [super setFrameSize:size];
    if (_agent && _context && width!=self.frame.size.width) axio_text_changed(_context, false);
}
- (void)setSelectedRanges:(NSArray<NSValue *> *)ranges affinity:(NSSelectionAffinity)affinity
              stillSelecting:(BOOL)selecting {
    if (![ranges isEqualToArray:self.selectedRanges]) {
        _stamp++;
        if (!_draft) [self.enclosingScrollView.verticalRulerView setNeedsDisplay:YES];
        if (!_draft && _context) axio_text_changed(_context,false);
    }
    [super setSelectedRanges:ranges affinity:affinity stillSelecting:selecting];
}
- (BOOL)resignFirstResponder {
    _stamp++;
    return [super resignFirstResponder];
}
// Store native UTF-16 offsets once per edit. Cursor movement only needs
// a binary search, even for a large file full of short lines.
- (NSData *)lineStarts {
    if (!_starts) {
        NSUInteger at=0;
        NSString *source=self.string;
        NSMutableData *starts=[NSMutableData dataWithBytes:&at length:sizeof(at)];
        while (at<source.length) {
            NSUInteger content;
            [source getLineStart:NULL end:&at contentsEnd:&content forRange:NSMakeRange(at,0)];
            if (content<at) [starts appendBytes:&at length:sizeof(at)];
        }
        _starts=starts;
    }
    return _starts;
}
- (void)didChangeText {
    _starts=nil;
    _stamp++;
    _revision++;
    [super didChangeText];
    if (!_draft) [self.enclosingScrollView.verticalRulerView setNeedsDisplay:YES];
    if (_context) axio_text_changed(_context, true);
    [self setNeedsDisplay:YES];
}
- (void)replaceRange:(NSRange)range withDraft:(NSString *)value {
    NSUndoManager *history=self.undoManager;
    // AppKit normally wraps a manual group in the current event's group.
    // Close this one here so the next keystroke gets its own undo step.
    [self breakUndoCoalescing];
    BOOL automatic=history.groupsByEvent;
    history.groupsByEvent=NO;
    [history beginUndoGrouping];
    [self insertText:value replacementRange:range];
    [history endUndoGrouping];
    history.groupsByEvent=automatic;
    [self breakUndoCoalescing];
}
- (BOOL)editingSource {
    return !_draft && self.editable && !self.hasMarkedText && self.selectedRanges.count==1;
}
// Infer a single unit from the first indented lines. Leave existing tabs alone.
- (NSString *)indentation {
    NSString *s=self.string;
    NSUInteger smallest=4;
    for (NSUInteger i=0; i<MIN(8192,s.length);) {
        NSUInteger end,content;
        [s getLineStart:NULL end:&end contentsEnd:&content forRange:NSMakeRange(i,0)];
        if ([s characterAtIndex:i]=='\t') return @"\t";
        NSUInteger j=i;
        while (j<content && [s characterAtIndex:j]==' ') j++;
        if (j<content && j-i>=2) smallest=MIN(smallest,j-i);
        i=end;
    }
    return [@"    " substringToIndex:smallest];
}
- (void)shiftIndent:(BOOL)outdent {
    NSRange selection=self.selectedRange;
    NSString *s=self.string, *unit=[self indentation];
    NSRange lines=[s lineRangeForRange:selection];
    if (!outdent && !selection.length) {
        NSUInteger column=selection.location-lines.location;
        [self replaceRange:selection withDraft:[unit substringFromIndex:column%unit.length]];
        return;
    }
    NSMutableString *value=[NSMutableString string];
    NSUInteger removed=0;
    for (NSUInteger i=lines.location; i<NSMaxRange(lines);) {
        NSUInteger end;
        [s getLineStart:NULL end:&end contentsEnd:NULL forRange:NSMakeRange(i,0)];
        NSUInteger start=i;
        if (!outdent) [value appendString:unit];
        else if ([s characterAtIndex:i]=='\t') start++;
        else while (start-i<unit.length && start<end && [s characterAtIndex:start]==' ') start++;
        removed+=start-i;
        [value appendString:[s substringWithRange:NSMakeRange(start,end-start)]];
        i=end;
    }
    if (outdent && !removed) return;
    [self replaceRange:lines withDraft:value];
    self.selectedRange=selection.length ? NSMakeRange(lines.location,value.length) :
        NSMakeRange(MAX(lines.location+removed,selection.location)-removed,0);
    [self scrollRangeToVisible:self.selectedRange];
}
- (void)insertTab:(id)sender {
    if ([self editingSource]) [self shiftIndent:NO];
    else if (self.editable) [super insertTab:sender];
}
- (void)insertBacktab:(id)sender {
    if ([self editingSource]) [self shiftIndent:YES];
    else if (self.editable) [super insertBacktab:sender];
}
- (void)insertNewline:(id)sender {
    if (![self editingSource]) { [super insertNewline:sender]; return; }
    NSString *s=self.string;
    NSRange selection=self.selectedRange;
    NSUInteger start,end,content;
    [s getLineStart:&start end:&end contentsEnd:&content forRange:NSMakeRange(selection.location,0)];
    NSUInteger i=start;
    while (i<selection.location && ([s characterAtIndex:i]==' ' || [s characterAtIndex:i]=='\t')) i++;
    if (content==end && start)
        [s getLineStart:NULL end:&end contentsEnd:&content forRange:NSMakeRange(start-1,0)];
    NSString *separator=end>content ? [s substringWithRange:NSMakeRange(content,end-content)] : @"\n";
    NSString *indent=[s substringWithRange:NSMakeRange(start,i-start)];
    [self replaceRange:selection withDraft:[separator stringByAppendingString:indent]];
}
- (BOOL)recall:(BOOL)older {
    if (!_agent || !_prompts.count || self.hasMarkedText || self.undoManager.groupingLevel ||
        self.selectedRanges.count!=1 || self.selectedRange.length) return NO;
    if (!self.string.length) _distance=0;
    else if (!_distance || _recallStamp!=_stamp) return NO;
    if ((!older && !_distance) || (older && _distance==_prompts.count)) return NO;
    _distance=older ? _distance+1 : _distance-1;
    NSString *draft=_distance ? _prompts[_prompts.count-_distance] : @"";
    [self replaceRange:NSMakeRange(0,self.string.length) withDraft:draft];
    _recallStamp=_stamp;
    return YES;
}
- (void)moveUp:(id)sender {
    if (![self recall:YES]) [super moveUp:sender];
}
- (void)moveDown:(id)sender {
    if (![self recall:NO]) [super moveDown:sender];
}
- (void)drawRect:(NSRect)rect {
    [super drawRect:rect];
    if (_draft && !self.string.length) {
#if AXIO_VOICE_LOCAL
        NSString *prompt = @"Ask Axio on this Mac…";
#else
        NSString *prompt = @"Ask Axio about this project…";
#endif
        NSString *placeholder=_field?self.accessibilityLabel:_agent?prompt:@"Write a note or start a prompt…";
        [placeholder drawAtPoint:NSMakePoint(_field?9:16, _field?7:12)
            withAttributes:@{NSFontAttributeName:self.font,
               NSForegroundColorAttributeName:[NSColor colorWithWhite:.62 alpha:1]}];
    }
}
@end

static NSUInteger lineAt(NSData *lines, NSUInteger cursor) {
    const NSUInteger *starts=lines.bytes;
    NSUInteger left=0, right=lines.length/sizeof(NSUInteger);
    while (left<right) {
        NSUInteger mid=(left+right)/2;
        if (starts[mid]<=cursor) left=mid+1;
        else right=mid;
    }
    return left;
}

// Mirrors project::Review. The high bit marks a line without a terminator.
static NSString *reviewLabel(uint8_t mark) {
    NSString *sign=(mark&0x7f)=='+'?@"+":(mark&0x7f)=='-'?@"−":@"";
    return mark&0x80?[sign stringByAppendingString:@" EOF"]:sign;
}
static NSColor *reviewInk(uint8_t mark) {
    switch (mark&0x7f) {
        case '+': return [NSColor colorWithSRGBRed:.58 green:.92 blue:.74 alpha:1];
        case '-': return [NSColor colorWithSRGBRed:1 green:.68 blue:.69 alpha:1];
        default: return [NSColor colorWithWhite:.68 alpha:1];
    }
}

@interface AxioLines : NSRulerView
@end
@implementation AxioLines
- (BOOL)isFlipped { return YES; }
- (void)drawHashMarksAndLabelsInRect:(NSRect)dirty {
    AxioTextView *text=(AxioTextView *)self.clientView;
    if (!text) return;
    [text.backgroundColor setFill];
    // A ruler may receive the scroll view's entire dirty rectangle.
    NSRectFill(NSIntersectionRect(self.bounds,dirty));
    NSLayoutManager *layout=text.layoutManager;
    NSPoint origin=text.textContainerOrigin;
    // A clipped or temporarily detached native layer can have an empty
    // visibleRect while AppKit paints the full scroll view during a resize.
    NSClipView *clip=self.scrollView.contentView;
    NSRect visible=NSOffsetRect([text convertRect:clip.bounds fromView:clip],-origin.x,-origin.y);
    NSRange glyphs=[layout glyphRangeForBoundingRect:visible inTextContainer:text.textContainer];
    NSRange chars=[layout characterRangeForGlyphRange:glyphs actualGlyphRange:NULL];
    NSData *lines=text.lineStarts;
    const NSUInteger *starts=lines.bytes;
    NSUInteger current=lineAt(lines,text.selectedRange.location);
    NSFont *font=[NSFont monospacedDigitSystemFontOfSize:11*text.textScale weight:NSFontWeightRegular];
    for (NSUInteger i=lineAt(lines,chars.location)-1; i<lines.length/sizeof(NSUInteger); i++) {
        NSUInteger start=starts[i];
        if (start>NSMaxRange(chars)) break;
        NSRect box=start==text.string.length ? layout.extraLineFragmentRect :
            [layout lineFragmentRectForGlyphAtIndex:[layout glyphIndexForCharacterAtIndex:start] effectiveRange:NULL];
        NSPoint point=[self convertPoint:NSMakePoint(0,NSMidY(box)+origin.y) fromView:text];
        NSString *label;
        NSColor *ink;
        if (text.reviewMarks) {
            if (i>=text.reviewMarks.length) break;
            uint8_t tag=((const uint8_t *)text.reviewMarks.bytes)[i];
            label=reviewLabel(tag);
            if (!label.length) continue;
            ink=reviewInk(tag);
        } else {
            label=[NSString stringWithFormat:@"%lu",i+1];
            ink=i+1==current ? text.insertionPointColor : [NSColor colorWithWhite:.57 alpha:1];
        }
        NSDictionary *style=@{NSFontAttributeName:font, NSForegroundColorAttributeName:ink};
        NSSize size=[label sizeWithAttributes:style];
        [label drawAtPoint:NSMakePoint(self.bounds.size.width-size.width-3,floor(point.y-size.height/2))
            withAttributes:style];
    }
}
@end

@interface AxioScroll : NSScrollView
@end
@implementation AxioScroll
- (BOOL)acceptsFirstResponder {return YES;}
- (BOOL)becomeFirstResponder {
    // AppKit may undo a nested makeFirstResponder: while activating a window.
    // Forward after it settles, unless focus has moved somewhere else.
    dispatch_async(dispatch_get_main_queue(), ^{
        if (self.window.firstResponder==self) [self.window makeFirstResponder:self.documentView];
    });
    return YES;
}
@end

static AxioTextView *textView(void *view) {
    return (AxioTextView *)((__bridge NSScrollView *)view).documentView;
}

void *axio_text_create(void *context) {
    AxioScroll *scroll=[[AxioScroll alloc] initWithFrame:NSMakeRect(0,0,500,120)];
    scroll.hasVerticalScroller=YES;
    scroll.autohidesScrollers=YES;
    scroll.appearance=[NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    scroll.borderType=NSNoBorder;
    AxioTextView *text=[[AxioTextView alloc] initWithFrame:scroll.contentView.bounds];
    text.textScale=1;
    text.context=context;
    text.richText=NO;
    text.importsGraphics=NO;
    text.allowsUndo=YES;
    text.automaticQuoteSubstitutionEnabled=NO;
    text.automaticDashSubstitutionEnabled=NO;
    text.automaticTextReplacementEnabled=NO;
    text.automaticSpellingCorrectionEnabled=NO;
    text.automaticLinkDetectionEnabled=NO;
    text.continuousSpellCheckingEnabled=NO;
    text.textContainerInset=NSMakeSize(11,12);
    text.minSize=NSMakeSize(0,0);
    text.maxSize=NSMakeSize(CGFLOAT_MAX,CGFLOAT_MAX);
    text.verticallyResizable=YES;
    text.horizontallyResizable=NO;
    text.autoresizingMask=NSViewWidthSizable;
    text.textContainer.containerSize=NSMakeSize(scroll.contentSize.width,CGFLOAT_MAX);
    text.textContainer.widthTracksTextView=YES;
    text.insertionPointColor=[NSColor colorWithSRGBRed:.51 green:.71 blue:1 alpha:1];
    scroll.documentView=text;
    return (__bridge_retained void *)scroll;
}

void axio_text_release(void *view) {
    textView(view).context=NULL;
    CFRelease(view);
}
const char *axio_text_get(void *view,size_t *length) {
    NSString *value=textView(view).string;
    *length=[value lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    return value.UTF8String;
}
void axio_text_focus(void *view) {
    AxioTextView *text=textView(view);
    if (text.window && text.window.firstResponder!=text) [text.window makeFirstResponder:text];
}
// Measure wrapped lines in the real container. An empty final line lives
// outside usedRect, including the caret just after a trailing newline.
double axio_text_height(void *view, double *line) {
    AxioTextView *text=textView(view);
    NSLayoutManager *layout=text.layoutManager;
    *line=ceil([layout defaultLineHeightForFont:text.font]);
    NSRect visible=NSMakeRect(0, 0, text.textContainer.containerSize.width, 8 * *line);
    [layout ensureLayoutForBoundingRect:visible inTextContainer:text.textContainer];
    CGFloat used=NSMaxY([layout usedRectForTextContainer:text.textContainer]);
    if (layout.extraLineFragmentTextContainer==text.textContainer)
        used=MAX(used, NSMaxY(layout.extraLineFragmentRect));
    return ceil(MAX(*line, used));
}

// A file panel takes focus. Only a change of buffer or content invalidates
// recovery, unlike dictation which also depends on the insertion point.
uint64_t axio_revision(void *view) { return textView(view).revision; }
bool axio_recover(void *view, uint64_t revision, const char *s, size_t length) {
    AxioTextView *text=textView(view);
    if (!revision || revision!=text.revision || !text.editable || text.field ||
        (text.draft && text.string.length) || text.hasMarkedText ||
        text.undoManager.groupingLevel || !length) return false;
    NSString *value=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    if (!value) return false;
    [text replaceRange:NSMakeRange(0,text.string.length) withDraft:value];
    return [text.string isEqualToString:value];
}

// A result belongs to one uninterrupted selection in a focused prompt.
// Moving away and back, including undo, cannot revive a stale result.
uint64_t axio_draft_stamp(void *view) {
    AxioTextView *text=textView(view);
    return text.agent && text.editable && text.window.firstResponder==text &&
        !text.hasMarkedText && text.selectedRanges.count==1 ? text.stamp : 0;
}
bool axio_draft_insert(void *view, uint64_t stamp, const char *s, size_t length) {
    if (!stamp || stamp!=axio_draft_stamp(view) || !length) return false;
    AxioTextView *text=textView(view);
    NSString *value=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    NSUndoManager *history=text.undoManager;
    if (!value || history.groupingLevel) return false;
    [text replaceRange:text.selectedRange withDraft:value];
    return text.stamp!=stamp;
}
bool axio_selection(void *view, size_t *start, size_t *end) {
    AxioTextView *text=textView(view);
    if (text.hasMarkedText || text.selectedRanges.count!=1 || !text.selectedRange.length) return false;
    NSRange selection=text.selectedRange;
    *start=[[text.string substringToIndex:selection.location] lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    *end=*start+[[text.string substringWithRange:selection] lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    return true;
}
bool axio_append_context(void *view, const char *s, size_t length) {
    AxioTextView *text=textView(view);
    if (!text.agent || !text.editable || text.hasMarkedText || text.undoManager.groupingLevel || !length) return false;
    NSString *value=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    if (!value) return false;
    uint64_t stamp=text.stamp;
    [text replaceRange:NSMakeRange(text.string.length,0) withDraft:value];
    return text.stamp!=stamp;
}
void axio_prompt_history(void *view,const char *bytes,size_t length) {
    NSData *data=[NSData dataWithBytes:bytes length:length];
    textView(view).prompts=[NSJSONSerialization JSONObjectWithData:data options:0 error:nil];
}
void axio_text_history(bool redo) {
    NSResponder *target=NSApp.keyWindow.firstResponder;
    if ([target isKindOfClass:AxioTextView.class])
        [target tryToPerform:redo ? @selector(redo:) : @selector(undo:) with:nil];
}
size_t axio_cursor(void *view) {return textView(view).selectedRange.location;}
size_t axio_current_line(void *view) {
    return lineAt(textView(view).lineStarts,axio_cursor(view));
}
size_t axio_current_column(void *view) {
    AxioTextView *text=textView(view);
    if (text.column && text.columnStamp==text.stamp) return text.column;
    NSUInteger start=((const NSUInteger *)text.lineStarts.bytes)[axio_current_line(view)-1];
    __block NSUInteger column=1;
    [text.string enumerateSubstringsInRange:NSMakeRange(start,axio_cursor(view)-start)
        options:NSStringEnumerationByComposedCharacterSequences|NSStringEnumerationSubstringNotRequired
        usingBlock:^(NSString *part,NSRange range,NSRange whole,BOOL *stop){ column++; }];
    text.columnStamp=text.stamp;
    text.column=column;
    return column;
}

// Build a bounded result first. AppKit then receives a single undoable edit.
// A single replacement only acts on an exact, currently selected match.
NSInteger axio_replace(void *view,const char *s,size_t length,const char *bytes,size_t size,bool all) {
    AxioTextView *text=textView(view);
    if (text.draft || !text.editable || text.hasMarkedText || text.undoManager.groupingLevel) return -1;
    const NSUInteger limit=1024*1024;
    if (size>limit || memchr(bytes,0,size)) return -2;
    NSString *query=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    NSString *value=[[NSString alloc] initWithBytes:bytes length:size encoding:NSUTF8StringEncoding];
    if (!value || !query.length) return 0;
    NSString *source=text.string;
    NSRange range=all?NSMakeRange(0,source.length):text.selectedRange;
    NSUInteger at=0, count=0, copied=0;
    NSMutableString *result=[NSMutableString string];
    while (at<source.length) {
        NSRange hit=nextMatch(source,query,at);
        if (hit.location==NSNotFound) break;
        at=NSMaxRange(hit);
        if (!all && !NSEqualRanges(hit,range)) continue;
        count++;
        if (!all) break;
        @autoreleasepool {
            [result appendString:[source substringWithRange:NSMakeRange(copied,hit.location-copied)]];
            [result appendString:value];
        }
        if (result.length>limit) return -2;
        copied=at;
    }
    if (!count) return 0;
    if (all) {
        [result appendString:[source substringFromIndex:copied]];
        value=result;
    }
    NSUInteger kept=all?0:[source lengthOfBytesUsingEncoding:NSUTF8StringEncoding]-
        [[source substringWithRange:range] lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if (kept+[value lengthOfBytesUsingEncoding:NSUTF8StringEncoding]>limit) return -2;
    [text replaceRange:range withDraft:value];
    [text scrollRangeToVisible:text.selectedRange];
    return count;
}

bool axio_jump_to(void *view,size_t line,size_t column) {
    AxioTextView *text=textView(view);
    NSData *lines=text.lineStarts;
    if (!line || !column || line>lines.length/sizeof(NSUInteger)) return false;
    __block NSUInteger pos=((const NSUInteger *)lines.bytes)[line-1];
    if (column>1) {
        NSUInteger end;
        [text.string getLineStart:NULL end:NULL contentsEnd:&end forRange:NSMakeRange(pos,0)];
        __block NSUInteger remaining=column-1;
        [text.string enumerateSubstringsInRange:NSMakeRange(pos,end-pos)
            options:NSStringEnumerationByComposedCharacterSequences|NSStringEnumerationSubstringNotRequired
            usingBlock:^(NSString *part,NSRange range,NSRange whole,BOOL *stop){
                pos=NSMaxRange(range);
                *stop=--remaining==0;
            }];
        if (remaining) return false;
    }
    text.selectedRange=NSMakeRange(pos,0);
    [text scrollRangeToVisible:text.selectedRange];
    return true;
}
bool axio_jump_line(void *view,size_t line) {
    return axio_jump_to(view,line,1);
}
void axio_text_forget(void *view,const char *key) {
    [textView(view) forget:@(key)];
}
static void sizeRuler(AxioTextView *text) {
    CGFloat width=text.reviewMarks || text.lineStarts.length/sizeof(NSUInteger)>9999 ? 56 : 36;
    text.enclosingScrollView.verticalRulerView.ruleThickness=ceil(width*text.textScale);
}

static void applyFont(AxioTextView *text) {
    CGFloat scale=text.textScale;
    text.font=text.field?[NSFont systemFontOfSize:13*scale]:
        text.draft?[NSFont systemFontOfSize:15*scale]:
        [NSFont monospacedSystemFontOfSize:14*scale weight:NSFontWeightRegular];
    if (text.field) text.textContainerInset=NSMakeSize(4,MAX(1,floor((32-ceil(text.font.ascender-text.font.descender))/2)));
}

void axio_text_scale(void *view,double scale) {
    AxioTextView *text=textView(view);
    if (text.textScale==scale) return;
    AxioReadingPosition at=readingPosition(text);
    text.textScale=scale;
    applyFont(text);
    if (text.enclosingScrollView.rulersVisible) sizeRuler(text);
    restoreReadingPosition(text,at);
}

void axio_text_set(void *view,const char *s,size_t length,int mode,size_t cursor,const char *key) {
    AxioTextView *text=textView(view);
    [text setAside];
    text.agent=mode==3;
    text.field=mode>=4 && mode!=9;
    text.textContainerInset=text.field?NSMakeSize(4,7):NSMakeSize(11,12);
    text.draft=mode==0||text.agent||text.field;
    text.editable=mode!=2 && mode!=9;
    text.accessibilityLabel=mode==16?@"Search changed lines":mode==15?@"Search settings":mode==14?@"New file path":mode==12?@"Find text in project":mode==11?@"Replace with":mode==10?@"Search agent activity":mode==9?@"Terminal output":mode==7?@"File name or path, optional line and column":mode==8?@"Search commands":mode==6?@"Find":mode==4?@"Search chats":mode==5?@"Chat name":text.agent?@"Agent prompt":mode==0?@"Draft":(mode==1?@"File editor":@"Review edits");
    NSColor *bg=text.draft?[NSColor colorWithSRGBRed:27/255. green:29/255. blue:35/255. alpha:1]:
        [NSColor colorWithSRGBRed:18/255. green:20/255. blue:26/255. alpha:1];
    text.backgroundColor=bg;
    text.enclosingScrollView.backgroundColor=bg;
    text.string=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    applyFont(text);
    text.textColor=[NSColor colorWithSRGBRed:.88 green:.90 blue:.95 alpha:1];
    // Replacing the string keeps the first character's attributes, so a
    // review that opens with a changed line would tint everything after it.
    [text.textStorage removeAttribute:NSBackgroundColorAttributeName range:NSMakeRange(0,text.textStorage.length)];
    NSMutableDictionary *typing=[text.typingAttributes mutableCopy];
    [typing removeObjectForKey:NSBackgroundColorAttributeName];
    text.typingAttributes=typing;
    NSScrollView *pane=text.enclosingScrollView;
    if (mode==1 || mode==2) {
        if (!pane.hasVerticalRuler) {
            pane.verticalRulerView=[[AxioLines alloc] initWithScrollView:pane orientation:NSVerticalRuler];
            pane.hasVerticalRuler=YES;
            pane.verticalRulerView.clientView=text;
        }
        sizeRuler(text);
        [pane.verticalRulerView setNeedsDisplay:YES];
    }
    pane.rulersVisible=mode==1;
    text.selectedRange=NSMakeRange(MIN(cursor,text.string.length),0);
    [text scrollRangeToVisible:text.selectedRange];
    [text resume:@(key)];
    [text setNeedsDisplay:YES];
}

void axio_review_lines(void *view, const uint8_t *marks, size_t count) {
    AxioTextView *text=textView(view);
    text.reviewMarks=[NSData dataWithBytes:marks length:count];
    NSString *source=text.string;
    [text.textStorage beginEditing];
    __block NSUInteger row=0;
    [source enumerateSubstringsInRange:NSMakeRange(0,source.length)
      options:NSStringEnumerationByLines|NSStringEnumerationSubstringNotRequired
      usingBlock:^(NSString *line,NSRange range,NSRange whole,BOOL *stop) {
        if (row>=count) { *stop=YES; return; }
        uint8_t tag=marks[row++]&0x7f;
        if (tag!='+' && tag!='-') return;
        NSColor *ink=reviewInk(tag);
        [text.textStorage addAttribute:NSForegroundColorAttributeName value:ink range:range];
        [text.textStorage addAttribute:NSBackgroundColorAttributeName value:[ink colorWithAlphaComponent:.11] range:range];
    }];
    [text.textStorage endEditing];
    sizeRuler(text);
    text.enclosingScrollView.rulersVisible=YES;
    [text.enclosingScrollView.verticalRulerView setNeedsDisplay:YES];
}

// Separate adjacent words at a caret, without changing literal selection replacements.
bool axio_dictate(void *view, uint64_t stamp, const char *s, size_t length) {
    if (!stamp || stamp!=axio_draft_stamp(view)) return false;
    AxioTextView *text=textView(view);
    NSRange range=text.selectedRange;
    NSString *words=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    if (!words.length) return false;
    NSCharacterSet *letters=NSCharacterSet.alphanumericCharacterSet;
    if (!range.length && range.location &&
        [letters characterIsMember:[text.string characterAtIndex:range.location-1]] &&
        [letters characterIsMember:[words characterAtIndex:0]]) {
        words=[@" " stringByAppendingString:words];
    }
    if (!range.length && range.location<text.string.length &&
        [letters characterIsMember:[text.string characterAtIndex:range.location]] &&
        [letters characterIsMember:[words characterAtIndex:words.length-1]]) {
        words=[words stringByAppendingString:@" "];
    }
    return axio_draft_insert(view,stamp,words.UTF8String,[words lengthOfBytesUsingEncoding:NSUTF8StringEncoding]);
}

void axio_select_output(void *view) {
    AxioTextView *text=textView(view);
    if (!text.editable) text.selectedRange=NSMakeRange(0,text.string.length);
}
void axio_focus_query(void *view) {
    AxioTextView *text=textView(view);
    if (!text.field) return;
    axio_text_focus(view);
    // GPUI may attach the field just after this frame callback.
    if (!text.hasMarkedText) text.selectedRange=NSMakeRange(0,text.string.length);
}

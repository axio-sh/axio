#import <AppKit/AppKit.h>

extern void axio_text_changed(void *context);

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
@property(nonatomic) BOOL draft;
@property(nonatomic) BOOL agent;
@property(nonatomic) BOOL field;
@end

@implementation AxioTextView {
    NSUndoManager *_history;
    NSMutableDictionary<NSString *, AxioHistory *> *_histories;
    NSMutableArray<NSString *> *_recent;
    NSString *_key;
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
- (void)didChangeText {
    [super didChangeText];
    if (_context) axio_text_changed(_context);
    [self setNeedsDisplay:YES];
}
- (void)drawRect:(NSRect)rect {
    [super drawRect:rect];
    if (_draft && !self.string.length) {
        NSString *placeholder=_field?self.accessibilityLabel:_agent?@"Ask Axio about this project…":@"Write a note or start a prompt…";
        [placeholder drawAtPoint:NSMakePoint(_field?9:16, _field?7:12)
            withAttributes:@{NSFontAttributeName:self.font,
               NSForegroundColorAttributeName:[NSColor colorWithWhite:.62 alpha:1]}];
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
void axio_text_history(bool redo) {
    NSResponder *target=NSApp.keyWindow.firstResponder;
    if ([target isKindOfClass:AxioTextView.class])
        [target tryToPerform:redo ? @selector(redo:) : @selector(undo:) with:nil];
}
size_t axio_cursor(void *view) {return textView(view).selectedRange.location;}
void axio_text_forget(void *view,const char *key) {
    [textView(view) forget:@(key)];
}
void axio_text_set(void *view,const char *s,size_t length,int mode,size_t cursor,const char *key) {
    AxioTextView *text=textView(view);
    [text setAside];
    text.agent=mode==3;
    text.field=mode>=4;
    text.textContainerInset=text.field?NSMakeSize(4,7):NSMakeSize(11,12);
    text.draft=mode==0||text.agent||text.field;
    text.editable=mode!=2;
    text.accessibilityLabel=mode==4?@"Search chats":mode==5?@"Chat name":text.agent?@"Agent prompt":mode==0?@"Draft":(mode==1?@"File editor":@"Review edits");
    NSColor *bg=text.draft?[NSColor colorWithSRGBRed:27/255. green:29/255. blue:35/255. alpha:1]:
        [NSColor colorWithSRGBRed:18/255. green:20/255. blue:26/255. alpha:1];
    text.backgroundColor=bg;
    text.enclosingScrollView.backgroundColor=bg;
    text.string=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    text.font=text.field?[NSFont systemFontOfSize:13]:text.draft?[NSFont systemFontOfSize:15]:[NSFont monospacedSystemFontOfSize:14 weight:NSFontWeightRegular];
    text.textColor=[NSColor colorWithSRGBRed:.88 green:.90 blue:.95 alpha:1];
    // Replacing the string keeps the first character's attributes, so a
    // review that opens with a changed line would tint everything after it.
    [text.textStorage removeAttribute:NSBackgroundColorAttributeName range:NSMakeRange(0,text.textStorage.length)];
    NSMutableDictionary *typing=[text.typingAttributes mutableCopy];
    [typing removeObjectForKey:NSBackgroundColorAttributeName];
    text.typingAttributes=typing;
    if (mode==2) {
        NSString *source=text.string;
        [text.textStorage beginEditing];
        [source enumerateSubstringsInRange:NSMakeRange(0,source.length)
          options:NSStringEnumerationByLines usingBlock:^(NSString *line,NSRange range,NSRange whole,BOOL *stop){
            if ([line hasPrefix:@"+ "]||[line hasPrefix:@"- "]) {
                BOOL add=[line hasPrefix:@"+"];
                NSColor *ink=add?[NSColor colorWithSRGBRed:.58 green:.92 blue:.74 alpha:1]:
                    [NSColor colorWithSRGBRed:1 green:.68 blue:.69 alpha:1];
                [text.textStorage addAttribute:NSForegroundColorAttributeName value:ink range:range];
                [text.textStorage addAttribute:NSBackgroundColorAttributeName value:[ink colorWithAlphaComponent:.11] range:range];
            }
        }];
        [text.textStorage endEditing];
    }
    text.selectedRange=NSMakeRange(MIN(cursor,text.string.length),0);
    [text scrollRangeToVisible:text.selectedRange];
    [text resume:@(key)];
    [text setNeedsDisplay:YES];
}

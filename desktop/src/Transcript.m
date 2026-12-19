#import "TextScale.h"

extern void axio_transcript_link(void *context, const char *href);

// Marks the characters of one block that has a filled shape behind it. The
// value is unique to the block, so neighbouring blocks stay separate.
static NSString *const AxioShape=@"AxioShape";

static const CGFloat kColumn=736;
static const CGFloat kPad=12;

// Draws the rounded fills behind prompts and code, the bar beside a quote
// and the line of a rule, none of which a text attribute can express.
@interface AxioLayout : NSLayoutManager
@end
@implementation AxioLayout
- (void)drawBackgroundForGlyphRange:(NSRange)glyphs atPoint:(NSPoint)origin {
    [super drawBackgroundForGlyphRange:glyphs atPoint:origin];
    NSTextStorage *storage=self.textStorage;
    NSTextContainer *container=self.textContainers.firstObject;
    NSRange shown=[self characterRangeForGlyphRange:glyphs actualGlyphRange:NULL];
    NSUInteger at=shown.location;
    while (at<NSMaxRange(shown)) {
        NSRange whole;
        NSDictionary *shape=[storage attribute:AxioShape atIndex:at
            longestEffectiveRange:&whole inRange:NSMakeRange(0,storage.length)];
        at=NSMaxRange(whole);
        if (!shape) continue;
        NSRange range=[self glyphRangeForCharacterRange:whole actualCharacterRange:NULL];
        __block NSRect used=NSZeroRect;
        [self enumerateLineFragmentsForGlyphRange:range usingBlock:^(NSRect rect,NSRect usedRect,
            NSTextContainer *c,NSRange r,BOOL *stop) {
            used=NSIsEmptyRect(used)?usedRect:NSUnionRect(used,usedRect);
        }];
        NSParagraphStyle *style=[storage attribute:NSParagraphStyleAttributeName
            atIndex:whole.location effectiveRange:NULL];
        CGFloat left=style.headIndent-kPad;
        CGFloat right=container.size.width+style.tailIndent+kPad;
        NSRect box=NSMakeRect(origin.x+left,origin.y+NSMinY(used)-8,right-left,NSHeight(used)+16);
        [(NSColor *)shape[@"color"] setFill];
        NSString *kind=shape[@"kind"];
        if ([kind isEqualToString:@"bar"]) {
            box=NSMakeRect(origin.x+left,origin.y+NSMinY(used),3,NSHeight(used));
            [[NSBezierPath bezierPathWithRoundedRect:box xRadius:1.5 yRadius:1.5] fill];
        } else if ([kind isEqualToString:@"rule"]) {
            NSRectFill(NSMakeRect(origin.x+left+kPad,origin.y+NSMidY(used),right-left-2*kPad,1));
        } else {
            CGFloat radius=[shape[@"radius"] doubleValue];
            [[NSBezierPath bezierPathWithRoundedRect:box xRadius:radius yRadius:radius] fill];
        }
    }
}
@end

@interface AxioTranscript : NSTextView <NSTextViewDelegate>
@property(nonatomic) void *context;
@property(nonatomic) NSDictionary<NSString *, NSColor *> *palette;
@property(nonatomic) CGFloat textScale;
@property(nonatomic) BOOL follow;
@property(nonatomic) BOOL searching;
@end

@implementation AxioTranscript {
    NSString *_key;
    NSMutableArray<NSString *> *_lines;
    NSMutableArray<NSNumber *> *_starts;
    NSUInteger _shapes;
}
// Keep the text in a readable column, centred in a wide pane.
- (void)setFrameSize:(NSSize)size {
    [super setFrameSize:size];
    CGFloat side=MAX(20,floor((size.width-kColumn)/2));
    if (self.textContainerInset.width!=side) self.textContainerInset=NSMakeSize(side,18);
}
- (BOOL)textView:(NSTextView *)view clickedOnLink:(id)link atIndex:(NSUInteger)index {
    if (_context && [link isKindOfClass:NSString.class]) axio_transcript_link(_context,[link UTF8String]);
    // Handled here, so AppKit never opens an address by itself.
    return YES;
}

- (NSFont *)font:(CGFloat)size bold:(BOOL)bold italic:(BOOL)italic code:(BOOL)code {
    NSFont *font=code?[NSFont monospacedSystemFontOfSize:(size-1)*_textScale weight:bold?NSFontWeightSemibold:NSFontWeightRegular]
        :[NSFont systemFontOfSize:size*_textScale weight:bold?NSFontWeightSemibold:NSFontWeightRegular];
    if (italic) {
        NSFontDescriptor *slanted=[font.fontDescriptor fontDescriptorWithSymbolicTraits:
            font.fontDescriptor.symbolicTraits|NSFontDescriptorTraitItalic];
        font=[NSFont fontWithDescriptor:slanted size:font.pointSize]?:font;
    }
    return font;
}
- (NSDictionary *)shape:(NSString *)kind color:(NSString *)color radius:(CGFloat)radius {
    return @{@"id":@(++_shapes),@"kind":kind,@"color":_palette[color],@"radius":@(radius)};
}
- (void)add:(NSString *)text to:(NSMutableAttributedString *)out with:(NSDictionary *)attributes {
    [out appendAttributedString:[[NSAttributedString alloc] initWithString:text attributes:attributes]];
}

// One block of the conversation as text that ends its own paragraph.
- (NSAttributedString *)build:(NSDictionary *)block {
    NSString *kind=block[@"k"];
    NSInteger level=[block[@"n"] integerValue];
    BOOL quoted=[block[@"q"] boolValue];
    BOOL code=[kind isEqualToString:@"code"]||[kind isEqualToString:@"table"];
    BOOL prompt=[kind isEqualToString:@"prompt"];
    BOOL heading=[kind isEqualToString:@"h"];
    BOOL label=[kind isEqualToString:@"label"];
    NSMutableParagraphStyle *style=[[NSMutableParagraphStyle alloc] init];
    CGFloat indent=quoted?16:0;
    CGFloat size=14;
    style.lineSpacing=5;
    style.paragraphSpacing=11;
    NSMutableDictionary *base=[NSMutableDictionary dictionary];
    base[NSForegroundColorAttributeName]=_palette[quoted?@"secondary":@"text"];
    if (heading) {
        size=level<=1?20:level==2?17:15;
        style.paragraphSpacingBefore=level<=2?10:6;
        style.paragraphSpacing=8;
    } else if ([kind isEqualToString:@"item"]) {
        indent+=level*20;
        style.tabStops=@[[[NSTextTab alloc] initWithTextAlignment:NSTextAlignmentLeft location:indent+22 options:@{}]];
        style.firstLineHeadIndent=indent;
        indent+=22;
        style.paragraphSpacing=5;
    } else if (code) {
        indent+=kPad;
        style.tailIndent=-kPad;
        style.lineSpacing=3;
        style.paragraphSpacing=0;
        base[AxioShape]=[self shape:@"fill" color:@"code" radius:8];
    } else if (prompt) {
        indent=64+kPad;
        style.tailIndent=-kPad;
        style.paragraphSpacing=0;
        base[AxioShape]=[self shape:@"fill" color:@"prompt" radius:13];
    } else if ([kind isEqualToString:@"head"]) {
        style.paragraphSpacing=7;
        style.paragraphSpacingBefore=8;
    } else if (label) {
        size=12;
        base[NSForegroundColorAttributeName]=_palette[@"muted"];
    } else if ([kind isEqualToString:@"rule"]) {
        base[AxioShape]=[self shape:@"rule" color:@"rule" radius:0];
    }
    if (quoted && !code) base[AxioShape]=[self shape:@"bar" color:@"rule" radius:0];
    if (![kind isEqualToString:@"item"]) style.firstLineHeadIndent=indent;
    style.headIndent=indent;
    base[NSParagraphStyleAttributeName]=style;
    base[NSFontAttributeName]=[self font:size bold:heading italic:NO code:code];

    NSMutableAttributedString *out=[[NSMutableAttributedString alloc] init];
    NSDictionary *small=({
        NSMutableDictionary *d=[base mutableCopy];
        d[NSFontAttributeName]=[NSFont systemFontOfSize:11.5*_textScale weight:NSFontWeightMedium];
        d[NSForegroundColorAttributeName]=_palette[@"muted"];
        d;
    });
    // Space around a filled block sits outside its fill, on lines of its own.
    NSDictionary *(^gap)(CGFloat)=^(CGFloat height) {
        NSMutableParagraphStyle *line=[[NSMutableParagraphStyle alloc] init];
        line.minimumLineHeight=line.maximumLineHeight=height;
        return @{NSParagraphStyleAttributeName:line,NSFontAttributeName:[NSFont systemFontOfSize:4]};
    };
    if (code||prompt) [self add:@"\n" to:out with:gap(8)];
    if (prompt) [self add:@"You\n" to:out with:small];
    NSString *action=[block[@"a"] isKindOfClass:NSString.class]?block[@"a"]:nil;
    if ([kind isEqualToString:@"code"]) {
        NSString *language=[block[@"l"] length]?block[@"l"]:@"Code";
        [self add:language to:out with:small];
        if (action) {
            NSMutableDictionary *copy=[small mutableCopy];
            copy[NSLinkAttributeName]=action;
            [self add:@"   " to:out with:small];
            [self add:@"Copy" to:out with:copy];
        }
        [self add:@"\n" to:out with:small];
    }
    if ([kind isEqualToString:@"item"] && [block[@"l"] length]) {
        NSMutableDictionary *marker=[base mutableCopy];
        marker[NSForegroundColorAttributeName]=_palette[@"muted"];
        [self add:[block[@"l"] stringByAppendingString:@"\t"] to:out with:marker];
    }
    for (NSArray *run in block[@"r"]) {
        NSInteger bits=[run[1] integerValue];
        NSString *href=[run[2] isKindOfClass:NSString.class]?run[2]:nil;
        NSMutableDictionary *attributes=[base mutableCopy];
        if (prompt) attributes[@"AxioQuestion"]=@YES;
        if (!label && ![kind isEqualToString:@"head"] && ![kind isEqualToString:@"rule"])
            attributes[@"AxioMessage"]=@YES;
        BOOL inlineCode=(bits&4) && !code;
        attributes[NSFontAttributeName]=[self font:size bold:heading||(bits&1) italic:(bits&2)!=0 code:code||inlineCode];
        if (inlineCode) attributes[NSBackgroundColorAttributeName]=_palette[@"code"];
        if (bits&8) attributes[NSStrikethroughStyleAttributeName]=@(NSUnderlineStyleSingle);
        if (bits&16) attributes[NSForegroundColorAttributeName]=_palette[@"muted"];
        if (bits&32) attributes[NSForegroundColorAttributeName]=_palette[@"success"];
        if (bits&64) attributes[NSForegroundColorAttributeName]=_palette[@"warning"];
        if (href) {
            attributes[NSLinkAttributeName]=href;
            // An address from the reply is underlined. An action of the app is not.
            if (![href hasPrefix:@"axio:"]) attributes[NSUnderlineStyleAttributeName]=@(NSUnderlineStyleSingle);
        }
        [self add:run[0] to:out with:attributes];
    }
    if ([kind isEqualToString:@"rule"]) [self add:@"\u00a0" to:out with:base];
    [self add:@"\n" to:out with:base];
    if (code||prompt) [self add:@"\n" to:out with:gap(prompt?20:14)];
    return out;
}

- (BOOL)atEnd {
    NSClipView *clip=self.enclosingScrollView.contentView;
    return NSMaxY(clip.bounds)>=NSHeight(self.frame)-24;
}
- (void)latest {
    [self.layoutManager ensureLayoutForTextContainer:self.textContainer];
    [self sizeToFit];
    [self scrollPoint:NSMakePoint(0,MAX(0,NSHeight(self.frame)-NSHeight(self.enclosingScrollView.contentView.bounds)))];
}
// Replace the conversation from the first block that changed. Text above
// it is untouched, so a reply can grow without moving what is being read
// or losing a selection there.
- (void)show:(NSArray<NSString *> *)lines key:(NSString *)key {
    BOOL reset=![key isEqualToString:_key];
    if (reset) {
        _key=[key copy];
        _lines=[NSMutableArray array];
        _starts=[NSMutableArray array];
    }
    NSUInteger same=0;
    while (same<_lines.count && same<lines.count && [_lines[same] isEqualToString:lines[same]]) same++;
    if (!reset && same==_lines.count && same==lines.count) return;
    BOOL follow=reset||_follow||(!_searching && [self atEnd]);
    NSPoint origin=self.enclosingScrollView.contentView.bounds.origin;
    NSRange selected=self.selectedRange;
    NSString *match=_searching && selected.length ? [self.string substringWithRange:selected] : nil;
    _follow=NO;
    NSTextStorage *storage=self.textStorage;
    NSUInteger start=same<_starts.count?_starts[same].unsignedIntegerValue:storage.length;
    if (reset) start=0;
    [storage beginEditing];
    [storage deleteCharactersInRange:NSMakeRange(start,storage.length-start)];
    [_lines removeObjectsInRange:NSMakeRange(same,_lines.count-same)];
    [_starts removeObjectsInRange:NSMakeRange(same,_starts.count-same)];
    for (NSUInteger i=same;i<lines.count;i++) {
        NSDictionary *block=[NSJSONSerialization JSONObjectWithData:
            [lines[i] dataUsingEncoding:NSUTF8StringEncoding] options:0 error:NULL];
        [_starts addObject:@(storage.length)];
        [_lines addObject:lines[i]];
        if ([block isKindOfClass:NSDictionary.class]) [storage appendAttributedString:[self build:block]];
    }
    [storage endEditing];
    if (_searching && !follow) {
        if (match && NSMaxRange(selected)<=storage.length &&
            [match isEqualToString:[storage.string substringWithRange:selected]]) self.selectedRange=selected;
        [self scrollPoint:origin];
    } else if (follow) {
        [self latest];
    }
}

// Tab walks the links of a focused conversation, as it would on a page.
- (BOOL)step:(BOOL)forward {
    NSTextStorage *storage=self.textStorage;
    NSRange selected=self.selectedRange;
    NSRange search=forward?NSMakeRange(NSMaxRange(selected),storage.length-NSMaxRange(selected))
        :NSMakeRange(0,selected.location);
    __block NSRange found=NSMakeRange(NSNotFound,0);
    [storage enumerateAttribute:NSLinkAttributeName inRange:search
        options:forward?0:NSAttributedStringEnumerationReverse
        usingBlock:^(id value,NSRange range,BOOL *stop) {
            if (value) {
                found=range;
                *stop=YES;
            }
        }];
    if (found.location==NSNotFound) return NO;
    self.selectedRange=found;
    [self scrollRangeToVisible:found];
    return YES;
}
- (BOOL)activate {
    NSRange selected=self.selectedRange;
    if (!selected.length) return NO;
    NSRange whole;
    id link=[self.textStorage attribute:NSLinkAttributeName atIndex:selected.location
        longestEffectiveRange:&whole inRange:NSMakeRange(0,self.textStorage.length)];
    if (!link || !NSEqualRanges(whole,selected)) return NO;
    return [self textView:self clickedOnLink:link atIndex:selected.location];
}
@end

static AxioTranscript *transcript(void *view) {
    return (AxioTranscript *)((__bridge NSScrollView *)view).documentView;
}

static NSColor *rgba(NSNumber *value) {
    unsigned long v=value.unsignedLongValue;
    return [NSColor colorWithSRGBRed:((v>>24)&255)/255. green:((v>>16)&255)/255.
        blue:((v>>8)&255)/255. alpha:(v&255)/255.];
}

// `palette` is a JSON object of colour roles as 0xRRGGBBAA numbers.
void *axio_transcript_create(void *context,const char *palette) {
    NSScrollView *scroll=[[NSScrollView alloc] initWithFrame:NSMakeRect(0,0,600,400)];
    scroll.hasVerticalScroller=YES;
    scroll.autohidesScrollers=YES;
    scroll.appearance=[NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    scroll.borderType=NSNoBorder;
    NSTextStorage *storage=[[NSTextStorage alloc] init];
    AxioLayout *layout=[[AxioLayout alloc] init];
    [storage addLayoutManager:layout];
    NSTextContainer *container=[[NSTextContainer alloc] initWithSize:NSMakeSize(scroll.contentSize.width,CGFLOAT_MAX)];
    container.widthTracksTextView=YES;
    [layout addTextContainer:container];
    AxioTranscript *text=[[AxioTranscript alloc] initWithFrame:scroll.contentView.bounds textContainer:container];
    NSDictionary *numbers=[NSJSONSerialization JSONObjectWithData:
        [NSData dataWithBytes:palette length:strlen(palette)] options:0 error:NULL];
    NSMutableDictionary *colors=[NSMutableDictionary dictionary];
    for (NSString *role in numbers) colors[role]=rgba(numbers[role]);
    text.textScale=1;
    text.palette=colors;
    text.context=context;
    text.delegate=text;
    text.editable=NO;
    text.selectable=YES;
    text.richText=YES;
    text.importsGraphics=NO;
    text.automaticLinkDetectionEnabled=NO;
    text.automaticDataDetectionEnabled=NO;
    text.displaysLinkToolTips=NO;
    text.minSize=NSMakeSize(0,0);
    text.maxSize=NSMakeSize(CGFLOAT_MAX,CGFLOAT_MAX);
    text.verticallyResizable=YES;
    text.horizontallyResizable=NO;
    text.autoresizingMask=NSViewWidthSizable;
    text.backgroundColor=colors[@"panel"];
    scroll.backgroundColor=colors[@"panel"];
    text.linkTextAttributes=@{NSForegroundColorAttributeName:colors[@"link"],
        NSCursorAttributeName:NSCursor.pointingHandCursor};
    text.selectedTextAttributes=@{NSBackgroundColorAttributeName:colors[@"selection"]};
    text.accessibilityLabel=@"Conversation";
    scroll.documentView=text;
    return (__bridge_retained void *)scroll;
}
void axio_transcript_scale(void *view,double scale) {
    AxioTranscript *text=transcript(view);
    if (scale==text.textScale) return;
    CGFloat ratio=scale/text.textScale;
    BOOL follow=!text.searching && [text atEnd];
    AxioReadingPosition at=readingPosition(text);
    text.textScale=scale;
    // Restyle the live runs in place. Rebuilding the conversation would
    // discard a selection, the link under it and pending Find matches.
    NSTextStorage *storage=text.textStorage;
    [storage beginEditing];
    [storage enumerateAttribute:NSFontAttributeName inRange:NSMakeRange(0,storage.length)
        options:0 usingBlock:^(NSFont *font,NSRange range,BOOL *stop) {
            if (!font || font.pointSize==4) return;
            NSFont *sized=[NSFont fontWithDescriptor:font.fontDescriptor size:font.pointSize*ratio];
            if (sized) [storage addAttribute:NSFontAttributeName value:sized range:range];
        }];
    [storage endEditing];
    if (follow) [text latest];
    else restoreReadingPosition(text,at);
}

void axio_transcript_release(void *view) {
    transcript(view).context=NULL;
    CFRelease(view);
}
// `lines` holds one JSON block per line. `key` names the conversation.
void axio_transcript_set(void *view,const char *key,const char *lines,size_t length) {
    NSString *all=[[NSString alloc] initWithBytes:lines length:length encoding:NSUTF8StringEncoding];
    NSArray *split=all.length?[all componentsSeparatedByString:@"\n"]:@[];
    [transcript(view) show:split key:@(key)];
}
// A prompt was just sent, so its reply is what the reader wants next.
void axio_transcript_follow(void *view) {
    transcript(view).follow=YES;
}
void axio_transcript_start(void *view) {
    AxioTranscript *text=transcript(view);
    text.follow=NO;
    text.selectedRange=NSMakeRange(0,0);
    [text scrollPoint:NSZeroPoint];
}
void axio_transcript_latest(void *view) {
    [transcript(view) latest];
}
bool axio_transcript_step(void *view,bool forward) {
    return [transcript(view) step:forward];
}
// Start the walk from the edge that focus arrived over.
void axio_transcript_enter(void *view,bool forward) {
    AxioTranscript *text=transcript(view);
    text.selectedRange=NSMakeRange(forward?0:text.textStorage.length,0);
}
bool axio_transcript_activate(void *view) {
    return [transcript(view) activate];
}
void axio_announce(const char *text) {
    id target=NSApp.mainWindow?:NSApp.windows.firstObject;
    if (!target) return;
    NSAccessibilityPostNotificationWithUserInfo(target,NSAccessibilityAnnouncementRequestedNotification,
        @{NSAccessibilityAnnouncementKey:@(text),NSAccessibilityPriorityKey:@(NSAccessibilityPriorityMedium)});
}

void axio_transcript_searching(void *view, bool searching) {
    transcript(view).searching=searching;
}

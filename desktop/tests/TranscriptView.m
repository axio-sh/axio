#import "../src/Find.m"
#import "../src/Transcript.m"

static NSMutableArray<NSString *> *followed;
void axio_transcript_link(void *context, const char *href) {
    [followed addObject:@(href)];
}

static void expect(BOOL condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "TranscriptView: %s\n", message);
        exit(1);
    }
}

static NSString *block(NSString *kind, NSArray *runs, NSString *action) {
    NSDictionary *value = @{@"k": kind, @"n": @1, @"q": @NO, @"r": runs, @"l": @"sh",
        @"a": action ?: NSNull.null};
    NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:NULL];
    return [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
}
static NSArray *run(NSString *text, int style, NSString *href) {
    return @[text, @(style), href ?: NSNull.null];
}
static void show(void *view, const char *key, NSArray<NSString *> *lines) {
    const char *joined = [lines componentsJoinedByString:@"\n"].UTF8String;
    axio_transcript_set(view, key, joined, strlen(joined));
}
static NSFont *fontAt(void *view, NSString *needle) {
    NSTextStorage *storage = transcript(view).textStorage;
    NSRange range = [storage.string rangeOfString:needle];
    expect(range.location != NSNotFound, "expected text is missing");
    return [storage attribute:NSFontAttributeName atIndex:range.location effectiveRange:NULL];
}
static CGFloat top(void *view) {
    return ((__bridge NSScrollView *)view).contentView.bounds.origin.y;
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        followed = [NSMutableArray array];
        const char *palette = "{\"text\":4042455295,\"secondary\":3251165439,\"muted\":2847065343,"
            "\"link\":2595880959,\"success\":2279718399,\"warning\":3937894143,\"panel\":269554175,"
            "\"prompt\":539573247,\"code\":303307519,\"rule\":724449279,\"selection\":2360279864}";
        void *view = axio_transcript_create((void *)1, palette);
        AxioTranscript *text = transcript(view);

        NSString *prompt = block(@"prompt", @[run(@"Where is the tide set?", 0, nil)], nil);
        NSString *head = block(@"head", @[run(@"Axio", 1, nil), run(@"  Responding", 16, nil),
            run(@"Copy", 0, @"axio:copy/0")], nil);
        NSString *heading = block(@"h", @[run(@"Findings", 0, nil)], nil);
        NSString *body = block(@"p", @[run(@"See ", 0, nil), run(@"tide.rs", 0, @"src/tide.rs"),
            run(@" and ", 0, nil), run(@"height", 4, nil)], nil);
        NSString *code = block(@"code", @[run(@"cargo test\n  --locked", 0, nil)], @"axio:code/0/0");
        show(view, "chat 1 0", @[prompt, head, heading, body, code]);

        NSString *shown = text.string;
        NSUInteger order[] = {
            [shown rangeOfString:@"Where is the tide set?"].location,
            [shown rangeOfString:@"Axio"].location,
            [shown rangeOfString:@"Findings"].location,
            [shown rangeOfString:@"See tide.rs and height"].location,
            [shown rangeOfString:@"cargo test\n  --locked"].location,
        };
        for (int i = 0; i < 5; i++) {
            expect(order[i] != NSNotFound, "a block is missing or its text was altered");
            expect(i == 0 || order[i - 1] < order[i], "blocks are out of order");
        }
        expect(!text.editable && text.selectable, "the conversation must be selectable and read-only");
        expect(fontAt(view, @"Findings").pointSize > fontAt(view, @"See ").pointSize,
            "a heading is no larger than body text");
        expect(fontAt(view, @"cargo test").fixedPitch && fontAt(view, @"height").fixedPitch,
            "code is not in a fixed-width font");
        expect(!fontAt(view, @"See ").fixedPitch, "body text is in the code font");
        NSRange link = [shown rangeOfString:@"tide.rs"];
        text.selectedRange=link;
        axio_transcript_scale(view,1.5);
        expect(NSEqualRanges(text.selectedRange,link) && [text.string isEqual:shown],
            "zoom lost the selected link");
        expect(fontAt(view,@"See ").pointSize==21 && fontAt(view,@"Findings").pointSize==30 &&
            fontAt(view,@"height").fixedPitch && fabs(fontAt(view,@"height").pointSize-19.5)<0.01,
            "zoom must apply to body, headings and inline code");
        show(view,"chat 1 0",@[prompt,head,heading,body,code,block(@"p",@[run(@"New reply",0,nil)],nil)]);
        expect(fontAt(view,@"New reply").pointSize==21,"new content reverted to default size");
        axio_transcript_scale(view,1);
        show(view,"chat 1 0",@[prompt,head,heading,body,code]);
        expect(fontAt(view,@"See ").pointSize==14,"reset did not restore the original size");
        expect([[text.textStorage attribute:NSLinkAttributeName atIndex:link.location effectiveRange:NULL]
            isEqual:@"src/tide.rs"], "a link lost its destination");

        // A reply that grows must leave everything above it alone.
        NSRange picked = [shown rangeOfString:@"tide set"];
        text.selectedRange = picked;
        // Everything up to the end of the paragraph before the code block.
        NSUInteger kept = NSMaxRange([shown rangeOfString:@"See tide.rs and height\n"]);
        NSAttributedString *before = [text.textStorage attributedSubstringFromRange:NSMakeRange(0, kept)];
        NSString *grown = block(@"code", @[run(@"cargo test\n  --locked\n  --offline", 0, nil)], @"axio:code/0/0");
        NSString *after = block(@"p", @[run(@"Done.", 0, nil)], nil);
        show(view, "chat 1 0", @[prompt, head, heading, body, grown, after]);
        expect([[text.textStorage attributedSubstringFromRange:NSMakeRange(0, kept)] isEqualToAttributedString:before],
            "text above a growing reply changed");
        expect(NSEqualRanges(text.selectedRange, picked), "a selection above a growing reply was lost");
        expect([text.string containsString:@"--offline"] && [text.string containsString:@"Done."],
            "new text did not appear");

        // Tab walks links in order and Return follows the one selected.
        axio_transcript_enter(view, true);
        expect(!axio_transcript_activate(view), "activated with no link selected");
        NSArray *wanted = @[@"axio:copy/0", @"src/tide.rs", @"axio:code/0/0"];
        for (NSString *href in wanted) {
            expect(axio_transcript_step(view, true), "a link was skipped going forward");
            expect(axio_transcript_activate(view), "the selected link did not activate");
            expect([followed.lastObject isEqualToString:href], "links were visited out of order");
        }
        expect(!axio_transcript_step(view, true), "stepped past the last link");
        axio_transcript_enter(view, false);
        expect(axio_transcript_step(view, false) && axio_transcript_activate(view)
            && [followed.lastObject isEqualToString:@"axio:code/0/0"], "walking back did not start at the last link");
        expect(followed.count == 4, "a link fired more than once");

        // While reading earlier text the view stays put. At the end it follows.
        NSScrollView *scroll = (__bridge NSScrollView *)view;
        NSMutableArray *many = [NSMutableArray arrayWithArray:@[prompt, head]];
        for (int i = 0; i < 80; i++)
            [many addObject:block(@"p", @[run([NSString stringWithFormat:@"Line %d of the reply.", i], 0, nil)], nil)];
        show(view, "chat 1 1", many);
        expect(top(view) > 0, "a newly shown conversation did not open at its end");
        [text scrollPoint:NSZeroPoint];
        [scroll reflectScrolledClipView:scroll.contentView];
        expect(top(view) == 0, "could not scroll to the start");
        [many addObject:block(@"p", @[run(@"More arrives.", 0, nil)], nil)];
        show(view, "chat 1 1", many);
        expect(top(view) == 0, "the view jumped while earlier text was being read");
        [text scrollPoint:NSMakePoint(0, NSHeight(text.frame))];
        CGFloat end = top(view);
        [many addObject:block(@"p", @[run(@"And more.", 0, nil)], nil)];
        show(view, "chat 1 1", many);
        expect(top(view) > end, "the view did not follow new text at the end");

        // Reading inside the block that is still growing holds the view too.
        NSMutableString *paragraph = [NSMutableString string];
        for (int i = 0; i < 120; i++) [paragraph appendFormat:@"Sentence %d of one long paragraph. ", i];
        NSMutableArray *growing = [NSMutableArray arrayWithArray:@[prompt, head,
            block(@"p", @[run(paragraph, 0, nil)], nil)]];
        show(view, "chat 1 3", growing);
        [text scrollPoint:NSMakePoint(0, NSHeight(text.frame) / 2)];
        [scroll reflectScrolledClipView:scroll.contentView];
        AxioReadingPosition original=readingPosition(text);
        axio_transcript_scale(view,1.5);
        NSUInteger glyph=[text.layoutManager glyphIndexForCharacterAtIndex:original.character];
        NSRect line=[text.layoutManager lineFragmentRectForGlyphAtIndex:glyph effectiveRange:NULL];
        expect(fabs(line.origin.y+text.textContainerOrigin.y+original.offset-top(view))<2,
            "resizing lost the top of the paragraph being read");
        axio_transcript_scale(view,1);
        CGFloat reading = top(view);
        expect(reading > 0, "could not scroll into the paragraph");
        [paragraph appendString:@"One more sentence arrives."];
        growing[2] = block(@"p", @[run(paragraph, 0, nil)], nil);
        show(view, "chat 1 3", growing);
        expect(top(view) == reading, "the view moved while the growing block was being read");

        text.searching=YES;
        size_t current=0;
        expect(axio_find(view,"Sentence 119",12,0,&current)==1, "last sentence not found");
        NSRange match=text.selectedRange;
        CGFloat anchored=top(view);
        [paragraph appendString:[@" Continuing the reply." stringByPaddingToLength:3000 withString:@" more" startingAtIndex:0]];
        growing[2]=block(@"p", @[run(paragraph,0,nil)],nil);
        show(view,"chat 1 3",growing);
        expect(top(view)==anchored && NSEqualRanges(text.selectedRange,match),
            "streaming moved the reader or lost the selected match inside a changing block");
        expect(axio_find(view,"Continuing",10,2,&current)==1 && current==0 &&
            top(view)==anchored, "a passive recount must not jump to a new match");
        text.searching=NO;
        axio_transcript_latest(view);
        expect([text atEnd] && NSEqualRanges(text.selectedRange,match),
            "jump to latest must keep the selection and show the end");

        axio_transcript_start(view);
        expect(top(view)==0 && text.selectedRange.location==0 && text.selectedRange.length==0,
            "showing older history must start at the newly revealed messages");
        [paragraph appendString:@" Later."];
        growing[2]=block(@"p", @[run(paragraph,0,nil)],nil);
        show(view,"chat 1 3",growing);
        expect(top(view)==0,"streaming pulled the reader away from older messages");

        show(view, "chat 1 4", @[body, prompt]);
        expect(axio_find(view,"tide",4,3,&current)==2 && current==2 &&
            NSEqualRanges(text.selectedRange,[text.string rangeOfString:@"tide" options:NSBackwardsSearch]),
            "a saved prompt match selected the earlier reply instead");
        expect(axio_find(view,"tide",4,-1,&current)==2 && current==1,
            "normal Find navigation must still visit replies");

        show(view,"paged",@[block(@"label",@[run(@"Tide",0,nil)],nil),
            block(@"p",@[run(@"Café ",0,nil),run(@"tide",1,nil)],nil),prompt]);
        expect(axio_message_count("Café tide",10,"cafe\u0301 tide",11)==1,
               "background matching must handle canonical equivalents");
        expect(axio_message_find(view,"tide",4,1,&current)==2 && current==1 &&
            NSEqualRanges(text.selectedRange,[text.string rangeOfString:@"tide"]),
            "a navigation label must not enter the paged result count");
        expect(axio_message_find(view,"tide",4,2,&current)==2 && current==2 &&
            NSEqualRanges(text.selectedRange,[text.string rangeOfString:@"tide" options:NSBackwardsSearch]),
            "message hit ordinal lost the question");
        NSRange beforeMiss=text.selectedRange;
        expect(axio_message_find(view,"tide",4,0,&current)==2 && current==2 &&
            NSEqualRanges(text.selectedRange,beforeMiss),"recount must preserve the selection");
        expect(axio_message_find(view,"cafe\u0301 tide",11,1,&current)==1 && current==1 &&
            NSEqualRanges(text.selectedRange,[text.string rangeOfString:@"Café tide"]),
            "a rendered match can span differently styled runs");
        NSString *earlier = @"axio:history/2/1/revision";
        NSString *newer = @"axio:history/2/3/revision";
        NSString *latest = @"axio:history/2/5/revision";
        NSString *previous = block(@"label", @[run(@"Saved · page 2 of 5   ", 16, nil),
            run(@"Show earlier messages", 0, earlier)], nil);
        NSString *next = block(@"label", @[run(@"Show newer messages", 0, newer),
            run(@"   ", 0, nil), run(@"Jump to latest", 0, latest)], nil);
        NSString *fragment = block(@"p", @[run(@"Continued 🦀 [unsafe](axio:copy/0)", 0, nil)], nil);
        show(view, "chat 1 4 2", @[previous, fragment, next]);
        [followed removeAllObjects];
        axio_transcript_enter(view, true);
        for (NSString *link in @[earlier, newer, latest]) {
            expect(axio_transcript_step(view, true) && axio_transcript_activate(view)
                && [followed.lastObject isEqualToString:link], "unexpected saved history action");
        }
        expect(!axio_transcript_step(view, true) && followed.count == 3,
            "plain message text became a navigation action");
        show(view, "chat 1 4 5", @[prompt]);
        expect(!axio_transcript_activate(view) && ![text.string containsString:@"Continued"],
            "a stale action or text survived the page switch");

        // Another conversation replaces the text outright.
        show(view, "chat 1 2", @[prompt]);
        expect(![text.string containsString:@"Line 3"], "an earlier conversation was left on screen");
        show(view, "chat 1 2", @[]);
        expect(text.string.length == 0, "an emptied conversation still shows text");

        axio_transcript_release(view);
    }
    puts("TranscriptView passed");
    return 0;
}

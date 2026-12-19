#import "../src/TextView.m"

// Route menu actions to the test window without bringing it on screen.
@interface TestApplication : NSApplication
@property(nonatomic, weak) NSWindow *testWindow;
@end
@implementation TestApplication
- (NSWindow *)keyWindow { return self.testWindow ?: [super keyWindow]; }
@end

void axio_text_changed(void *context, bool edited) {}

static void load(void *view, const char *value, int mode, const char *key) {
    axio_text_set(view, value, strlen(value), mode, strlen(value), key);
}

static void enterText(void *view, NSString *value) {
    axio_text_focus(view);
    AxioTextView *text = textView(view);
    [text insertText:value replacementRange:NSMakeRange(NSNotFound, 0)];
    [text breakUndoCoalescing];
    // Finish this event without spinning an interactive application loop.
    if (text.undoManager.groupingLevel) [text.undoManager endUndoGrouping];
}

static void expect(BOOL condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "TextViewUndo: %s\n", message);
        exit(1);
    }
}

static BOOL shows(void *view, NSString *value) {
    return [textView(view).string isEqualToString:value];
}

static void undo(void *view) {
    axio_text_focus(view);
    axio_text_history(false);
}

static void redo(void *view) {
    axio_text_focus(view);
    axio_text_history(true);
}

int main(void) {
    @autoreleasepool {
        [TestApplication sharedApplication];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 600, 400)
            styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
        [(TestApplication *)NSApp setTestWindow:window];
        expect(NSApp.keyWindow == window, "test window cannot receive key commands");
        void *chat = axio_text_create(NULL);
        void *file = axio_text_create(NULL);
        void *field = axio_text_create(NULL);
        [window.contentView addSubview:(__bridge NSView *)chat];
        [window.contentView addSubview:(__bridge NSView *)file];
        [window.contentView addSubview:(__bridge NSView *)field];
        load(chat, "", 3, "chat one");
        load(file, "source", 1, "file a");
        load(field, "", 14, "");
        expect(textView(field).field && [textView(field).accessibilityLabel isEqual:@"New file path"],
               "the file path has its own accessible field");
        load(field, "", 15, "");
        expect(textView(field).field && [textView(field).accessibilityLabel isEqual:@"Search settings"],
               "settings is distinct from the command palette");
        load(field, "wave.txt:2", 16, "");
        expect(textView(field).field && [textView(field).accessibilityLabel isEqual:@"Search changed lines"],
               "changed line search must have a distinct accessible field");
        load(field, "", 4, "");

        load(chat, "", 3, "recover");
        uint64_t revision=axio_revision(chat);
        axio_text_focus(chat);
        axio_text_focus(file);
        expect(axio_recover(chat,revision,"🍃",strlen("🍃")), "save panel focus changes must not lose a valid restore");
        expect(shows(chat,@"🍃") && !textView(chat).undoManager.groupingLevel, "recovery is a complete edit");
        expect(!axio_recover(chat,axio_revision(chat),"x",1), "never overwrite a prompt");
        undo(chat);
        expect(shows(chat,@""), "single undo removes restored draft");
        expect(!axio_recover(chat,revision,"x",1), "edit and undo must invalidate late recovery");
        revision=axio_revision(chat);
        load(chat, "", 3, "different");
        expect(!axio_recover(chat,revision,"x",1), "same text in different chat");
        load(file,"old",1,"source");
        expect(axio_recover(file,axio_revision(file),"new",3), "recover a clean file");
        undo(file);
        expect(shows(file,@"old"), "file recovery must undo in one step");
        load(file,"review",2,"");
        expect(!axio_recover(file,axio_revision(file),"x",1), "review is read only");
        load(file, "source", 1, "file a");

        load(chat, "", 3, "recall");
        const char *prompts="[\"Earlier ☃\",\"Latest α\"]";
        axio_prompt_history(chat,prompts,strlen(prompts));
        axio_text_focus(chat);
        [textView(chat) moveUp:nil];
        expect(shows(chat, @"Latest α"), "up in empty prompt recalls latest");
        [textView(chat) moveUp:nil];
        expect(shows(chat, @"Earlier ☃"), "up moves to earlier prompt");
        [textView(chat) moveDown:nil];
        expect(shows(chat, @"Latest α"), "down returns to newer prompt");
        [textView(chat) moveDown:nil];
        expect(shows(chat, @""), "down at newest restores empty draft");
        undo(chat);
        expect(shows(chat, @"Latest α"), "recall is undoable in one step");
        [textView(chat) setSelectedRange:NSMakeRange(textView(chat).string.length,0)];
        enterText(chat, @"!");
        [textView(chat) moveUp:nil];
        expect(shows(chat, @"Latest α!"), "history overwrote an edited draft");
        load(chat,"",3,"different chat");
        [textView(chat) moveUp:nil];
        expect(shows(chat,@""), "recall crossed chats");
        load(chat, "", 3, "chat one");

        // Each draft keeps its own history while another one is shown.
        enterText(chat, @"abc");
        expect(textView(chat).undoManager.canUndo, "typing should be undoable");
        load(chat, "second draft", 3, "chat two");
        undo(chat);
        expect(shows(chat, @"second draft"), "undo crossed chats");
        enterText(chat, @"!");
        load(chat, "abc", 3, "chat one");
        undo(chat);
        expect(shows(chat, @""), "a draft lost its undo while another chat was shown");
        redo(chat);
        expect(shows(chat, @"abc"), "a draft lost its redo while another chat was shown");
        load(chat, "second draft!", 3, "chat two");
        undo(chat);
        expect(shows(chat, @"second draft"), "the second draft lost its own undo");
        redo(chat);

        // Review replaces the editor text. Returning must restore the history.
        enterText(file, @" edited");
        load(file, "+ source edited\n", 2, "");
        undo(file);
        expect(shows(file, @"+ source edited\n"), "undo changed the read-only review");
        load(file, "source edited", 1, "file a");
        undo(file);
        expect(shows(file, @"source"), "undo was lost after reviewing edits");
        redo(file);
        expect(shows(file, @"source edited"), "redo was lost after reviewing edits");

        // Files keep separate histories, and only the focused editor changes.
        load(file, "another file", 1, "file b");
        undo(file);
        expect(shows(file, @"another file"), "undo crossed files");
        enterText(file, @"!");
        load(file, "source edited", 1, "file a");
        undo(chat);
        expect(shows(chat, @"second draft"), "chat lost its own undo");
        expect(shows(file, @"source edited"), "chat undo changed the file");
        undo(file);
        expect(shows(file, @"source"), "a file lost its undo while another file was shown");
        redo(file);
        load(file, "another file!", 1, "file b");
        undo(file);
        expect(shows(file, @"another file"), "the second file lost its own undo");
        redo(file);

        // History describes edits to one text. It cannot apply to another.
        load(file, "source edited", 1, "file a");
        load(file, "another file!", 1, "file b");
        load(file, "changed on disk", 1, "file a");
        undo(file);
        expect(shows(file, @"changed on disk"), "undo applied to text it was not recorded for");
        load(file, "another file!", 1, "file b");
        expect(textView(file).undoManager.canUndo, "the second file lost its history");
        axio_text_forget(file, "file b");
        undo(file);
        expect(shows(file, @"another file!"), "undo survived a reload from disk");

        // Fields without a key never inherit history.
        enterText(field, @"search");
        load(field, "rename", 5, "");
        undo(field);
        expect(shows(field, @"rename"), "search undo reached rename");

        load(field, "tide", 6, "");
        axio_focus_query(field);
        expect(NSApp.keyWindow.firstResponder==textView(field) &&
            NSEqualRanges(textView(field).selectedRange, NSMakeRange(0,4)),
            "reopening Find must select the previous query");
        enterText(field, @"reef");
        expect(shows(field, @"reef"), "reopening Find appended the next query");

        [(__bridge NSView *)field removeFromSuperview];
        axio_focus_query(field);
        expect(NSEqualRanges(textView(field).selectedRange,NSMakeRange(0,4)),
            "a Find field awaiting attachment must also select the query");
        [window.contentView addSubview:(__bridge NSView *)field];

        load(chat, "", 3, "reuse");
        enterText(chat, @"unsent");
        undo(chat);
        const char *prompt="an earlier prompt";
        expect(axio_draft_insert(chat, axio_draft_stamp(chat), prompt, strlen(prompt)), "reuse failed");
        expect(!textView(chat).undoManager.groupingLevel, "insertion left a group open");
        undo(chat);
        expect(shows(chat, @""), "undo failed to remove the reused prompt");
        redo(chat);
        expect(shows(chat, @"an earlier prompt"), "redo failed to restore the reused prompt");

        textView(chat).selectedRange=NSMakeRange(0,2);
        expect(axio_append_context(chat,"\nexcerpt",8),"append selection to prompt");
        expect(shows(chat,@"an earlier prompt\nexcerpt"),"context replaced draft text");
        undo(chat);
        expect(shows(chat,@"an earlier prompt"),"context must undo independently");
        const char *patch="\n\nwave.txt · Staged patch (snapshot)\n```diff\n@@ -1,1 +1,1 @@\n-x\n+🌊\n```\n";
        expect(axio_append_context(chat,patch,strlen(patch)), "append a reviewed patch");
        expect(shows(chat, [@"an earlier prompt" stringByAppendingString:@(patch)]) &&
               !textView(chat).undoManager.groupingLevel,"patch insertion must end its own edit");
        undo(chat);
        expect(shows(chat,@"an earlier prompt"),"one undo removes only the patch");
        uint64_t beforeZoom=axio_revision(chat);
        textView(chat).selectedRange=NSMakeRange(3,7);
        axio_text_scale(chat,1.5);
        expect(fabs(textView(chat).font.pointSize-22.5)<0.01 &&
            NSEqualRanges(textView(chat).selectedRange,NSMakeRange(3,7)) &&
            axio_revision(chat)==beforeZoom,"resizing a draft must not edit or lose selection");
        redo(chat);
        expect(shows(chat, [@"an earlier prompt" stringByAppendingString:@(patch)]),
            "text size must not invalidate redo");
        axio_text_scale(chat,1);
        load(file,"start\nend",1,"sized");
        axio_text_scale(file,1.5);
        expect(textView(file).font.pointSize==21 && textView(file).enclosingScrollView.verticalRulerView.ruleThickness>=54,
            "the editor and gutter must both scale");
        load(file,"+ changed",2,"");
        expect(textView(file).font.pointSize==21,"a new review must keep the selected size");
        axio_text_scale(file,0.85);
        expect(fabs(textView(file).font.pointSize-11.9)<0.01,"smaller review text");
        axio_text_scale(file,1);
        load(chat, "one", 3, "measure");
        double line=0;
        double first=axio_text_height(chat, &line);
        expect(line>0 && first>=line, "missing line height");
        load(chat, "one\n", 3, "measure");
        expect(axio_text_height(chat, &line)>first, "trailing newline did not grow");
        NSString *wide=[@"word " stringByPaddingToLength:100 withString:@"word " startingAtIndex:0];
        load(chat, wide.UTF8String, 3, "measure");
        double wrapped=axio_text_height(chat, &line);
        expect(wrapped>first, "soft wraps did not grow");
        [(__bridge NSScrollView *)chat setFrameSize:NSMakeSize(225, 60)];
        expect(axio_text_height(chat, &line)>wrapped, "narrowing the editor did not reflow");
        load(chat, "", 3, "measure");
        expect(axio_text_height(chat, &line)==first, "empty draft did not shrink");

        load(chat, "local", 0, "scratchpad");
        axio_text_focus(chat);
        expect(!axio_draft_stamp(chat) && !axio_draft_insert(chat, 1, "bad", 3),
            "scratchpad allowed as a prompt");
        load(chat, "Hold here", 3, "words");
        expect(axio_dictate(chat, axio_draft_stamp(chat), "explain this.", 13), "dictation failed");
        expect(shows(chat, @"Hold here explain this."), "dictation ran words together");
        undo(chat);
        expect(shows(chat, @"Hold here"), "separator must undo with the words");
        textView(chat).selectedRange=NSMakeRange(5,4);
        expect(axio_dictate(chat, axio_draft_stamp(chat), "there", 5), "replace failed");
        expect(shows(chat, @"Hold there"), "selection replacement added a space");

        load(chat, "A", 3, "typing");
        expect(axio_draft_insert(chat, axio_draft_stamp(chat), "B", 1), "insert failed");
        expect(!textView(chat).undoManager.groupingLevel, "dictation left a group open");
        enterText(chat, @"C");
        undo(chat);
        expect(shows(chat, @"AB"), "undo combined typing with dictation");
        undo(chat);
        expect(shows(chat, @"A"), "second undo did not remove dictation");

        load(chat, "🌊 old", 3, "dictation");
        axio_text_focus(chat);
        textView(chat).selectedRange=NSMakeRange(3,3);
        uint64_t stamp=axio_draft_stamp(chat);
        const char *phrase="send now 🐚";
        expect(stamp && axio_draft_insert(chat, stamp, phrase, strlen(phrase)), "dictation rejected");
        expect(shows(chat, @"🌊 send now 🐚"), "dictation replaced wrong text");
        expect(!axio_draft_insert(chat, stamp, phrase, strlen(phrase)), "duplicate final");
        expect(!textView(chat).undoManager.groupingLevel, "insertion left a group open");
        undo(chat);
        expect(shows(chat, @"🌊 old"), "dictation was not one edit");
        redo(chat);
        expect(shows(chat, @"🌊 send now 🐚"), "redo lost transcript");
        stamp=axio_draft_stamp(chat);
        textView(chat).selectedRange=NSMakeRange(0,0);
        expect(!axio_draft_insert(chat, stamp, phrase, strlen(phrase)), "selection moved");
        stamp=axio_draft_stamp(chat);
        // Typing follows the redo in a new event, without an application loop.
        [textView(chat).undoManager beginUndoGrouping];
        enterText(chat, @"x");
        undo(chat);
        expect(!axio_draft_insert(chat, stamp, phrase, strlen(phrase)), "edited then undid");
        stamp=axio_draft_stamp(chat);
        axio_text_focus(file);
        expect(!axio_draft_stamp(file) && !axio_draft_stamp(chat), "wrong target");
        axio_text_focus(chat);
        expect(!axio_draft_insert(chat, stamp, phrase, strlen(phrase)), "focus left and returned");
        stamp=axio_draft_stamp(chat);
        load(chat, "🌊 send now 🐚", 3, "another draft");
        expect(!axio_draft_insert(chat, stamp, phrase, strlen(phrase)), "draft changed");

        load(file, "one\r\n  🌊\r\nthree", 1, "indent");
        axio_text_focus(file);
        AxioTextView *code=textView(file);
        code.selectedRange=NSMakeRange(0,11);
        [code insertTab:nil];
        expect(shows(file,@"  one\r\n    🌊\r\nthree"), "indent only selected lines, preserve CRLF");
        expect(NSEqualRanges(code.selectedRange,NSMakeRange(0,15)), "keep selected lines");
        [code insertBacktab:nil];
        expect(shows(file,@"one\r\n  🌊\r\nthree"), "outdent both lines");
        undo(file);
        expect(shows(file,@"  one\r\n    🌊\r\nthree"), "one undo for outdent");
        undo(file);
        expect(shows(file,@"one\r\n  🌊\r\nthree"), "one undo for indent");
        load(file,"    x\n ",1,"spaces");
        [code insertTab:nil];
        expect(shows(file,@"    x\n    "), "advance to next space indent");
        [code insertBacktab:nil];
        expect(shows(file,@"    x\n") && code.selectedRange.location==6, "outdent caret");
        load(file,"\tx",1,"tabs");
        [code insertNewline:nil];
        expect(shows(file,@"\tx\n\t"), "new lines should inherit tabs");
        undo(file);
        expect(shows(file,@"\tx"), "one undo for line and indentation");
        load(file,"  one\r\ntwo",1,"crlf");
        code.selectedRange=NSMakeRange(5,0);
        [code insertNewline:nil];
        expect(shows(file,@"  one\r\n  \r\ntwo"), "preserve newline style");
        NSScrollView *pane=(__bridge NSScrollView *)file;
        expect(pane.rulersVisible && pane.hasVerticalRuler, "source should have line numbers");
        load(file,"fn visible_text() {\n    // readable even with a gutter\n}",1,"gutter");
        [pane layoutSubtreeIfNeeded];
        NSBitmapImageRep *image=[pane bitmapImageRepForCachingDisplayInRect:pane.bounds];
        [pane cacheDisplayInRect:pane.bounds toBitmapImageRep:image];
        BOOL ink=NO;
        for (NSInteger y=0; y<image.pixelsHigh && !ink; y+=2)
            for (NSInteger x=image.pixelsWide/6; x<image.pixelsWide/2 && !ink; x+=2)
                ink=[image colorAtX:x y:y].blueComponent>.65;
        expect(ink, "line number gutter covered the source");
        load(file,"+ review",2,"");
        [code insertTab:nil];
        expect(!pane.rulersVisible && shows(file,@"+ review"), "review remains reader only");
        expect(!((__bridge NSScrollView *)chat).rulersVisible, "no numbers on prompt");

        // Old histories are dropped, and their buffers still open cleanly.
        for (int i = 0; i < 80; i++) {
            NSString *key = [NSString stringWithFormat:@"file %d", i];
            load(file, "text", 1, key.UTF8String);
            enterText(file, @"!");
        }
        load(file, "text!", 1, "file 0");
        undo(file);
        expect(shows(file, @"text!"), "an evicted history was applied");
        load(file, "text!", 1, "file 79");
        undo(file);
        expect(shows(file, @"text"), "a recent history was dropped");

        axio_text_release(field);
        axio_text_release(file);
        axio_text_release(chat);
        puts("TextViewUndo passed");
    }
}

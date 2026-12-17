#import "../src/TextView.m"

// Route menu actions to the test window without bringing it on screen.
@interface TestApplication : NSApplication
@property(nonatomic, weak) NSWindow *testWindow;
@end
@implementation TestApplication
- (NSWindow *)keyWindow { return self.testWindow ?: [super keyWindow]; }
@end

void axio_text_changed(void *context) {}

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
        load(field, "", 4, "");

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

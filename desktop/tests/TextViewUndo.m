#import "../src/TextView.m"

// Route menu actions to the test window without bringing it on screen.
@interface TestApplication : NSApplication
@property(nonatomic, weak) NSWindow *testWindow;
@end
@implementation TestApplication
- (NSWindow *)keyWindow { return self.testWindow ?: [super keyWindow]; }
@end

void axio_text_changed(void *context) {}

static void load(void *view, const char *value, int mode) {
    axio_text_set(view, value, strlen(value), mode, strlen(value));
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
        load(chat, "", 3);
        load(file, "source", 1);
        load(field, "", 4);

        enterText(chat, @"abc");
        NSUndoManager *draft = textView(chat).undoManager;
        expect(draft.canUndo, "typing should be undoable");
        load(chat, "second draft", 3);
        if (draft.canUndo) [draft undo];
        expect([textView(chat).string isEqualToString:@"second draft"], "undo crossed chats");
        enterText(chat, @"!");
        axio_text_history(false);
        expect(draft.canRedo, "undo should enable redo");
        load(chat, "third draft", 3);
        expect(!draft.canRedo, "redo crossed chats");

        enterText(file, @" edited");
        enterText(chat, @"!");
        enterText(field, @"search");
        load(field, "rename", 5);
        expect(!textView(field).undoManager.canUndo, "search undo reached rename");
        axio_text_focus(chat);
        axio_text_history(false);
        expect([textView(chat).string isEqualToString:@"third draft"], "chat lost its own undo");
        expect([textView(file).string isEqualToString:@"source edited"], "chat undo changed file");
        axio_text_focus(file);
        axio_text_history(false);
        expect([textView(file).string isEqualToString:@"source"], "file lost its own undo");
        axio_text_history(true);
        expect([textView(file).string isEqualToString:@"source edited"], "file redo failed");
        load(file, "another file", 1);
        expect(!textView(file).undoManager.canUndo, "undo crossed files");
        expect(draft.canRedo, "switching files cleared chat redo");
        axio_text_release(field);
        axio_text_release(file);
        axio_text_release(chat);
        puts("TextViewUndo passed");
    }
}

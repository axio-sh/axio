#import "../src/TextView.m"

void axio_text_changed(void *context) {}

static void load(void *view, const char *value, int mode) {
    axio_text_set(view, value, strlen(value), mode, 0, "");
}

static void expect(BOOL condition, const char *message) {
    if (!condition) {
        fprintf(stderr, "TextViewReview: %s\n", message);
        exit(1);
    }
}

static BOOL tinted(void *view, NSUInteger index) {
    return [textView(view).textStorage attribute:NSBackgroundColorAttributeName
        atIndex:index effectiveRange:NULL] != nil;
}

static NSUInteger tintedCharacters(void *view) {
    NSTextStorage *storage = textView(view).textStorage;
    __block NSUInteger count = 0;
    [storage enumerateAttribute:NSBackgroundColorAttributeName
        inRange:NSMakeRange(0, storage.length) options:0
        usingBlock:^(id value, NSRange range, BOOL *stop) {
            if (value) count += range.length;
        }];
    return count;
}

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        void *file = axio_text_create(NULL);
        const char *review = "+ added\n  kept\n- removed\n";

        load(file, review, 2);
        expect(tinted(file, 0), "an added line should be tinted in review");
        expect(!tinted(file, 9), "an unchanged line was tinted in review");
        expect(tinted(file, 16), "a removed line should be tinted in review");

        // Returning to the editor must not inherit the first line's tint.
        load(file, "added\nkept\n", 1);
        expect(tintedCharacters(file) == 0, "review tint leaked into the editor");
        expect(textView(file).typingAttributes[NSBackgroundColorAttributeName] == nil,
            "new text would be typed with the review tint");
        AxioTextView *text = textView(file);
        [text insertText:@"typed " replacementRange:NSMakeRange(0, 0)];
        expect(tintedCharacters(file) == 0, "typed text picked up the review tint");

        load(file, review, 2);
        expect(tintedCharacters(file) == strlen("+ added") + strlen("- removed"),
            "a second review tinted lines that did not change");
        load(file, "", 3);
        expect(tintedCharacters(file) == 0, "review tint leaked into another editor mode");
        axio_text_release(file);
        puts("TextViewReview passed");
    }
}

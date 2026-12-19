#import <AppKit/AppKit.h>

// Query only the fixture process's own content view. This requests the
// same tree as an accessibility client without enabling a system service.
void axio_trial_request_tree(void) {
    for (NSWindow *window in NSApp.windows)
        (void)window.contentView.accessibilityChildren;
}

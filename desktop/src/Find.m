#import "Match.h"

// Search the displayed text. NSString and NSTextView both use UTF-16 offsets.
// 0 starts a search, ±1 steps with wraparound, 2 only refreshes the count.
// 3 opens a saved search on a question, even when an earlier reply quotes it.
static size_t findText(void *view, const char *s, size_t length, int step,
                       BOOL messages, size_t ordinal, size_t *index) {
    NSScrollView *scroll=(__bridge NSScrollView *)view;
    NSTextView *text=scroll.documentView;
    NSString *query=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
    NSString *source=text.string;
    NSRange selection=text.selectedRange, first=NSMakeRange(NSNotFound,0), last=first, choice=first;
    *index=0;
    if (!query.length) return 0;
    NSUInteger count=0;
    for (NSUInteger at=0; at<source.length;) {
        NSRange hit=nextMatch(source,query,at);
        if (hit.location==NSNotFound) break;
        at=NSMaxRange(hit);
        if (messages && ![text.textStorage attribute:@"AxioMessage" atIndex:hit.location effectiveRange:NULL])
            continue;
        if (!count) first=hit;
        last=hit;
        count++;
        if ((step==0 && count==ordinal) || (step==1 && !*index && hit.location>=NSMaxRange(selection)) ||
            (step==3 && !*index && [text.textStorage attribute:@"AxioQuestion" atIndex:hit.location effectiveRange:NULL]) ||
            (step==-1 && NSMaxRange(hit)<=selection.location) ||
            (step==2 && NSEqualRanges(hit,selection))) {
            choice=hit;
            *index=count;
        }
    }
    if (!count || step==2 || ((step==3 || messages) && !*index)) return count;
    if (!*index) {
        *index=step<0?count:1;
        choice=step<0?last:first;
    }
    text.selectedRange=choice;
    [text scrollRangeToVisible:choice];
    return count;
}

size_t axio_find(void *view, const char *s, size_t length, int step, size_t *index) {
    return findText(view,s,length,step,NO,1,index);
}

// Page navigation can select an exact hit. Zero counts without scrolling,
// SIZE_MAX locates the first question for Search saved.
size_t axio_message_find(void *view, const char *s, size_t length, size_t ordinal, size_t *index) {
    int step=ordinal==SIZE_MAX?3:ordinal?0:2;
    return findText(view,s,length,step,YES,ordinal,index);
}

size_t axio_message_count(const char *s,size_t length,const char *needle,size_t size) {
    @autoreleasepool {
        NSString *source=[[NSString alloc] initWithBytes:s length:length encoding:NSUTF8StringEncoding];
        NSString *query=[[NSString alloc] initWithBytes:needle length:size encoding:NSUTF8StringEncoding];
        NSUInteger count=0;
        for (NSUInteger at=0; at<source.length;) {
            NSRange hit=nextMatch(source,query,at);
            if (hit.location==NSNotFound) break;
            at=NSMaxRange(hit);
            count++;
        }
        return count;
    }
}

// This runs off the UI thread. Only immutable strings cross the search,
// with one UTF-16 offset per matching logical line.
size_t axio_matching_lines(const char *bytes,size_t length,const char *needle,size_t size,
                           size_t *offsets,size_t capacity) {
    @autoreleasepool {
        NSString *text=[[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
        NSString *query=[[NSString alloc] initWithBytes:needle length:size encoding:NSUTF8StringEncoding];
        NSUInteger count=0;
        for (NSUInteger at=0; at<text.length && count<capacity;) {
            NSRange hit=nextMatch(text,query,at);
            if (hit.location==NSNotFound) break;
            offsets[count++]=hit.location;
            at=NSMaxRange([text lineRangeForRange:hit]);
        }
        return count;
    }
}

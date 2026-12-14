// The Word and PDF writers consume the same immutable A4 rows. Core Text
// wraps each column separately. Only a single row and its lookahead are laid out.
#import <Foundation/Foundation.h>
#import <CoreText/CoreText.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ImageIO/ImageIO.h>

static const CGFloat left = 44, width = 507, top = 800, bottom = 60;

static CGColorRef color(NSString *hex) {
    unsigned rgb = (unsigned)strtoul(hex.UTF8String, NULL, 16);
    return CGColorCreateSRGB((rgb >> 16) / 255., ((rgb >> 8) & 255) / 255., (rgb & 255) / 255., 1);
}

static NSAttributedString *styled(NSString *text, CGFloat size, BOOL bold, NSString *hex) {
    CTFontRef font = CTFontCreateWithName(bold ? CFSTR("AppleSDGothicNeo-Bold") :
                                         CFSTR("AppleSDGothicNeo-Regular"), size, NULL);
    CGColorRef ink = color(hex);
    NSAttributedString *result = [[NSAttributedString alloc] initWithString:text attributes:@{
        (__bridge NSString *)kCTFontAttributeName:(__bridge id)font,
        (__bridge NSString *)kCTForegroundColorAttributeName:(__bridge id)ink
    }];
    CFRelease(font);
    CGColorRelease(ink);
    return result;
}

static void paint(CGContextRef context, NSString *hex, CGFloat x, CGFloat y, CGFloat w, CGFloat h) {
    CGColorRef fill = color(hex);
    CGContextSetFillColorWithColor(context, fill);
    CGContextFillRect(context, CGRectMake(x,y,w,h));
    CGColorRelease(fill);
}

static void drawLine(CGContextRef ctx, CTLineRef line, CGFloat x, CGFloat y) {
    CGContextSetTextPosition(ctx,x,y);
    CTLineDraw(line,ctx);
}

// The PDF and the embedded Word image use the same point coordinates.
// All chart sizes are bounded in the shared print plan.
static void chartLabel(CGContextRef ctx, NSString *text, CGFloat size, BOOL bold,
                       NSString *ink, CGFloat x, CGFloat y, CGFloat room, BOOL right) {
    CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)
        styled(text,size,bold,ink));
    CGFloat length = CTLineGetTypographicBounds(line,NULL,NULL,NULL);
    CGFloat scale = MIN(1,room/MAX(1,length));
    CGContextSaveGState(ctx);
    CGContextTranslateCTM(ctx,right ? x-length*scale : x,y);
    CGContextScaleCTM(ctx,scale,scale);
    drawLine(ctx,line,0,0);
    CGContextRestoreGState(ctx);
    CFRelease(line);
}

static void drawChart(CGContextRef ctx, NSDictionary *chart, CGFloat x, CGFloat y) {
    CGFloat h=[chart[@"height"] doubleValue];
    NSArray *bars=chart[@"bars"];
    NSString *accent=chart[@"accent"];
    CGContextSaveGState(ctx);
    CGContextTranslateCTM(ctx,x,y-h);
    CGContextSetTextMatrix(ctx,CGAffineTransformIdentity);
    paint(ctx,@"F4F7FB",0,0,width,h);
    paint(ctx,accent,0,0,2.5,h);
    chartLabel(ctx,chart[@"title"],12,YES,@"172D4A",14,h-18,320,NO);
    chartLabel(ctx,chart[@"source"],9,NO,@"495F76",width-14,h-18,148,YES);
    if ([chart[@"stacked"] boolValue]) {
        NSArray *inks=@[@"DFA06A",@"BE6733",@"7A371C",@"6C4A40"];
        CGFloat extent=width-28, start=14, col=extent/bars.count;
        for (NSUInteger i=0;i<bars.count;i++) {
            NSDictionary *bar=bars[i];
            CGFloat segment=extent*[bar[@"ratio"] doubleValue];
            CGFloat legend=14+i*col;
            paint(ctx,inks[i],start,41,segment,17);
            paint(ctx,inks[i],legend,23,8,8);
            chartLabel(ctx,bar[@"label"],10,YES,@"354B62",legend+13,23,col-18,NO);
            chartLabel(ctx,bar[@"value"],11,YES,accent,legend+13,8,col-18,NO);
            start+=segment;
        }
        CGContextRestoreGState(ctx);
        return;
    }
    CGFloat origin=134, span=width-origin-96;
    for (NSUInteger i=0;i<bars.count;i++) {
        NSDictionary *bar=bars[i];
        CGFloat mid=h-37-23*i;
        CGFloat ratio=[bar[@"ratio"] doubleValue];
        chartLabel(ctx,bar[@"label"],10.5,YES,@"354B62",14,mid-3.8,origin-24,NO);
        paint(ctx,@"DDE5EF",origin,mid-4,span,8);
        if (ratio>0) paint(ctx,accent,origin,mid-4,span*ratio,8);
        chartLabel(ctx,bar[@"value"],11.5,YES,accent,width-14,mid-4,74,YES);
    }
    CGContextRestoreGState(ctx);
}

bool malimana_chart_png(const uint8_t *bytes, size_t length, const char *path) {
    @autoreleasepool {
        NSDictionary *data=[NSJSONSerialization JSONObjectWithData:
            [NSData dataWithBytes:bytes length:length] options:0 error:NULL];
        if (![data isKindOfClass:NSDictionary.class]) return false;
        NSUInteger h=[data[@"height"] unsignedIntegerValue];
        if (h<1 || h>200) return false;
        CGColorSpaceRef space=CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        const size_t scale=4;
        CGContextRef ctx=CGBitmapContextCreate(NULL,width*scale,h*scale,8,0,space,(CGBitmapInfo)kCGImageAlphaPremultipliedLast);
        CGColorSpaceRelease(space);
        if (!ctx) return false;
        CGContextScaleCTM(ctx,scale,scale);
        drawChart(ctx,data,0,h);
        CGImageRef image=CGBitmapContextCreateImage(ctx);
        CGContextRelease(ctx);
        if (!image) return false;
        NSURL *url=[NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        CGImageDestinationRef dest=CGImageDestinationCreateWithURL((__bridge CFURLRef)url,CFSTR("public.png"),1,NULL);
        bool ok=false;
        if (dest) {
            CGImageDestinationAddImage(dest,image,NULL);
            ok=CGImageDestinationFinalize(dest);
            CFRelease(dest);
        }
        CGImageRelease(image);
        return ok;
    }
}

static void openPage(CGContextRef context, NSUInteger page) {
    CGPDFContextBeginPage(context,NULL);
    CGContextSetTextMatrix(context,CGAffineTransformIdentity);
    paint(context,@"CCD9E5",left,48,width,.6);
    CTLineRef label = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)
        styled(@"Malimana",10,YES,@"172D4A"));
    drawLine(context,label,left,30);
    CFRelease(label);
    NSString *pageText = [NSString stringWithFormat:@"%lu",(unsigned long)page];
    CTLineRef mark = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)
        styled(pageText,10,YES,@"172D4A"));
    drawLine(context,mark,left+width-CTLineGetTypographicBounds(mark,NULL,NULL,NULL),30);
    CFRelease(mark);
}

static CGFloat leftInset(NSDictionary *row, NSUInteger column) {
    return [row[@"side_pad"] doubleValue] + (column == 0 ? [row[@"inset"] doubleValue] : 0);
}

static NSArray *layout(NSDictionary *row) {
    NSMutableArray *columns = [NSMutableArray array];
    for (NSDictionary *cell in row[@"cells"]) {
        CGFloat rightInset = [row[@"side_pad"] doubleValue];
        CGFloat available = [cell[@"width"] doubleValue] - leftInset(row,columns.count) - rightInset;
        NSMutableArray *lines = [NSMutableArray array];
        for (NSDictionary *part in cell[@"lines"]) {
            CGFloat size = [part[@"size"] doubleValue];
            NSAttributedString *content = styled(part[@"text"], size, [part[@"bold"] boolValue], part[@"color"]);
            CTTypesetterRef setter = CTTypesetterCreateWithAttributedString((__bridge CFAttributedStringRef)content);
            for (CFIndex start=0; start<(CFIndex)content.length;) {
                CFIndex n = CTTypesetterSuggestLineBreak(setter,start,available);
                // Prefer a complete Korean word near the right edge.
                if (n>5 && start+n<(CFIndex)content.length) {
                    NSRange tail = NSMakeRange(start+n-n/4,n/4);
                    NSRange end = [content.string rangeOfCharacterFromSet:NSCharacterSet.whitespaceAndNewlineCharacterSet
                        options:NSBackwardsSearch range:tail];
                    if (end.location!=NSNotFound) n=NSMaxRange(end)-start;
                }
                if (!n) n = [content.string rangeOfComposedCharacterSequenceAtIndex:start].length;
                CTLineRef line = CTTypesetterCreateLine(setter,CFRangeMake(start,n));
                [lines addObject:@{@"line":CFBridgingRelease(line), @"height":@(size*1.45), @"size":@(size)}];
                start += n;
            }
            CFRelease(setter);
        }
        [columns addObject:lines];
    }
    return columns;
}

static CGFloat height(NSArray *columns, CGFloat pad) {
    CGFloat result=0;
    for (NSArray *col in columns) {
        CGFloat h=0;
        for (NSDictionary *line in col) h += [line[@"height"] doubleValue];
        result = MAX(result,h);
    }
    return result + 2*pad;
}

// Consume complete lines only. With unusually long tasks the four columns
// can continue independently, without truncating the other cells.
static CGFloat drawPart(CGContextRef context, NSDictionary *row, NSArray *cols,
                        NSUInteger offsets[], CGFloat y, BOOL *more) {
    CGFloat pad = [row[@"pad"] doubleValue], h=0;
    CGFloat used[4]={0};
    NSUInteger ends[4]={0};
    *more=NO;
    for (NSUInteger j=0; j<cols.count; j++) {
        NSArray *lines=cols[j];
        ends[j]=offsets[j];
        while (ends[j]<lines.count) {
            CGFloat next = used[j] + [lines[ends[j]][@"height"] doubleValue];
            if (next + 2*pad > y-bottom+.001) { *more=YES; break; }
            used[j]=next;
            ends[j]++;
        }
        h=MAX(h,used[j]);
    }
    if (!h && *more) return 0;
    h+=2*pad;
    if ([row[@"fill"] length]) {
        paint(context,row[@"fill"],left,y-h,width,h);
        if (!*more) paint(context,@"CBD8E5",left,y-h,width,.5);
        if ([row[@"stripe"] length]) paint(context,row[@"stripe"],left,y-h,2.5,h);
    }
    CGFloat x=left;
    for (NSUInteger j=0; j<cols.count; j++) {
        BOOL alignTop = [row[@"align_top"] boolValue];
        CGFloat cursor = y - (*more || alignTop ? pad : (h-used[j])/2);
        for (NSUInteger i=offsets[j]; i<ends[j]; i++) {
            NSDictionary *part=cols[j][i];
            drawLine(context,(__bridge CTLineRef)part[@"line"],x+leftInset(row,j),cursor-[part[@"size"] doubleValue]*1.09);
            cursor -= [part[@"height"] doubleValue];
        }
        offsets[j]=ends[j];
        x+=[row[@"cells"][j][@"width"] doubleValue];
    }
    return h;
}

// Never orphan a heading or a repeating table header. When the next row
// exceeds a full page, leave room for its first lines and let drawPart flow it.
static CGFloat reserveAfter(NSArray *rows, NSUInteger index, CGFloat available) {
    CGFloat reserve = 0;
    while ([rows[index][@"keep"] boolValue] && index+1 < rows.count) {
        NSDictionary *next = rows[++index];
        CGFloat pad = [next[@"pad"] doubleValue];
        CGFloat before = [next[@"before"] doubleValue];
        CGFloat h = next[@"chart"] ? [next[@"chart"][@"height"] doubleValue] : height(layout(next),pad);
        CGFloat nextHeight = before+h+[next[@"after"] doubleValue];
        if (reserve+nextHeight > available) {
            return reserve + MIN(MAX(0,available-reserve),before+MAX(72,2*pad+40));
        }
        reserve += nextHeight;
    }
    return reserve;
}

bool malimana_report_pdf(const uint8_t *bytes, size_t length, const char *path) {
    @autoreleasepool {
        NSArray *rows=[NSJSONSerialization JSONObjectWithData:[NSData dataWithBytes:bytes length:length] options:0 error:NULL];
        if (![rows isKindOfClass:NSArray.class] || !rows.count) return false;
        for (NSDictionary *row in rows)
            if (!row[@"chart"] && (![row[@"cells"] count] || [row[@"cells"] count]>4)) return false;
        NSURL *url=[NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
        CGRect sheet=CGRectMake(0,0,595.28,841.89);
        CGContextRef context=CGPDFContextCreateWithURL((__bridge CFURLRef)url,&sheet,NULL);
        if (!context) return false;
        NSUInteger page=1;
        CGFloat y=top;
        openPage(context,page);
        NSDictionary *header=nil;
        NSArray *headerColumns=nil;
        CGFloat headerHeight=0;
        BOOL ok=YES;
        for (NSUInteger i=0; i<rows.count && ok; i++) {
            @autoreleasepool {
                NSDictionary *row=rows[i];
                if ([row[@"header"] boolValue] || ![row[@"group"] isEqual:header[@"group"]]) {
                    header=nil;
                    headerColumns=nil;
                    headerHeight=0;
                }
                NSDictionary *chart=row[@"chart"];
                if (chart) {
                    CGFloat h=[chart[@"height"] doubleValue];
                    CGFloat gap=[row[@"before"] doubleValue];
                    if (y-bottom<h+gap) {
                        CGPDFContextEndPage(context);
                        openPage(context,++page);
                        y=top;
                    } else if (y<top) {
                        y-=gap;
                    }
                    drawChart(context,chart,left,y);
                    y-=h+[row[@"after"] doubleValue];
                    continue;
                }
                NSArray *cols=layout(row);
                CGFloat h=height(cols,[row[@"pad"] doubleValue]);
                CGFloat before=[row[@"before"] doubleValue];
                CGFloat lead=h+[row[@"after"] doubleValue];
                CGFloat capacity = top-bottom-headerHeight;
                CGFloat remaining = y-bottom-before;
                CGFloat need = lead+reserveAfter(rows,i,capacity-lead);
                BOOL newPage = y<top && remaining < (lead>capacity ? 72 : need);
                // The preceding heading already reserved this header and at
                // least the start of its first row. If their combined height
                // exceeds a page, split the row instead of orphaning the title.
                if (i>0 && [rows[i-1][@"keep"] boolValue] &&
                    ([row[@"header"] boolValue] || [rows[i-1][@"header"] boolValue]) &&
                    remaining >= MIN(lead,72)) {
                    newPage=NO;
                }
                BOOL more=NO;
                NSUInteger offsets[4]={0};
                do {
                    if (newPage || more) {
                        CGPDFContextEndPage(context);
                        openPage(context,++page);
                        y=top;
                        if (header) {
                            NSUInteger start[4]={0};
                            BOOL overflow=NO;
                            y-=drawPart(context,header,headerColumns,start,y,&overflow);
                        }
                    } else if (y<top) y-=before;
                    CGFloat drawn=drawPart(context,row,cols,offsets,y,&more);
                    if (!drawn && more) { ok=NO; break; }
                    y-=drawn;
                } while (more);
                y-=[row[@"after"] doubleValue];
                if ([row[@"header"] boolValue]) {
                    header=row;
                    headerColumns=cols;
                    headerHeight=h;
                }
            }
        }
        CGPDFContextEndPage(context);
        CGPDFContextClose(context);
        CGContextRelease(context);
        return ok;
    }
}

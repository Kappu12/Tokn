//! AppKit drawing in a flipped coordinate system shared with the Windows panel.
#![allow(unsafe_op_in_unsafe_fn, clippy::too_many_arguments)]
use objc2::{class, msg_send, runtime::AnyObject};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

pub type Id = *mut AnyObject;
pub fn point(x: f32, y: f32) -> NSPoint {
    NSPoint::new(x as f64, y as f64)
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> NSRect {
    NSRect::new(point(x, y), NSSize::new(w as f64, h as f64))
}
pub struct Canvas;
unsafe fn color(v: u32) -> Id {
    let part = |shift: u32| ((v >> shift) & 255) as f64 / 255.;
    msg_send![class!(NSColor),colorWithSRGBRed:part(16),green:part(8),blue:part(0),alpha:part(24)]
}
unsafe fn stroke(path: Id, width: f32, col: u32) {
    let _: () = msg_send![color(col), setStroke];
    let _: () = msg_send![path,setLineWidth:width as f64];
    let _: () = msg_send![path, stroke];
}
unsafe fn path() -> Id {
    msg_send![class!(NSBezierPath), bezierPath]
}
impl Canvas {
    pub fn background(&self, h: f32, opacity: u8) {
        unsafe {
            let border: Id = msg_send![class!(NSBezierPath),bezierPathWithRoundedRect:rect(0.5,0.5,389.,h-1.),xRadius:19f64,yRadius:19f64];
            let gradient: Id = msg_send![class!(NSGradient), alloc];
            let alpha = ((opacity as u32 * 255 + 50) / 100) << 24;
            let gradient: Id = msg_send![gradient,initWithStartingColor:color(alpha|0x333c4b),endingColor:color(alpha|0x151820)];
            let _: () = msg_send![gradient,drawInBezierPath:border,angle:90f64];
            let _: () = msg_send![gradient, release];
            stroke(border, 1., 0x42d8eaff);
        }
    }
    pub fn box_fill(&self, x: f32, y: f32, w: f32, h: f32, r: f32, col: u32) {
        unsafe {
            if w <= 0. || h <= 0. {
                return;
            }
            let p: Id = msg_send![class!(NSBezierPath),bezierPathWithRoundedRect:rect(x,y,w,h),xRadius:r as f64,yRadius:r as f64];
            let _: () = msg_send![color(col), setFill];
            let _: () = msg_send![p, fill];
        }
    }
    pub fn line(&self, x: f32, y: f32, u: f32, v: f32, width: f32, col: u32) {
        unsafe {
            let p = path();
            let _: () = msg_send![p,moveToPoint:point(x,y)];
            let _: () = msg_send![p,lineToPoint:point(u,v)];
            stroke(p, width, col);
        }
    }
    pub fn arc(&self, x: f32, y: f32, d: f32, a: f32, sweep: f32, width: f32, col: u32) {
        unsafe {
            let p = path();
            let _: () = msg_send![p,appendBezierPathWithArcWithCenter:point(x+d/2.,y+d/2.),radius:d as f64/2.,startAngle:a as f64,endAngle:(a+sweep) as f64];
            stroke(p, width, col);
        }
    }
    pub fn polygon(&self, points: &[NSPoint], col: u32) {
        unsafe {
            let p = path();
            let _: () = msg_send![p,moveToPoint:points[0]];
            for point in &points[1..] {
                let _: () = msg_send![p,lineToPoint:*point];
            }
            let _: () = msg_send![p, closePath];
            let _: () = msg_send![color(col), setFill];
            let _: () = msg_send![p, fill];
        }
    }
    pub fn logo(&self, x: f32, y: f32) {
        self.mark(x, y, 1., 0xfff6f7fa)
    }
    pub fn mark(&self, x: f32, y: f32, scale: f32, col: u32) {
        for pts in [
            [(4., 3.), (23., 3.), (20.5, 7.), (1.5, 7.)],
            [(9., 9.), (15., 9.), (8., 21.), (2., 21.)],
            [(17., 9.), (21., 9.), (16.5, 17.), (12.5, 17.)],
        ] {
            self.polygon(&pts.map(|(u, v)| point(x + u * scale, y + v * scale)), col);
        }
    }
    pub fn trend(&self, pts: &[NSPoint], y: f32, col: u32) {
        unsafe {
            let p = path();
            let _: () = msg_send![p,moveToPoint:pts[0]];
            for ab in pts.windows(2) {
                let x = (ab[0].x + ab[1].x) / 2.;
                let _: () = msg_send![p,curveToPoint:ab[1],controlPoint1:NSPoint::new(x,ab[0].y),controlPoint2:NSPoint::new(x,ab[1].y)];
            }
            stroke(p, 1.8, col);
            let _: () = msg_send![p,lineToPoint:point(366.,y+68.)];
            let _: () = msg_send![p,lineToPoint:point(24.,y+68.)];
            let _: () = msg_send![color(0x2190c8ff), setFill];
            let _: () = msg_send![p, fill];
        }
    }
    unsafe fn attrs(size: u8, bold: bool, col: u32) -> Id {
        let font: Id =
            msg_send![class!(NSFont),systemFontOfSize:size as f64,weight:if bold{0.3f64}else{0f64}];
        let attrs: Id = msg_send![class!(NSMutableDictionary), dictionary];
        let _: () = msg_send![attrs,setObject:font,forKey:&*NSString::from_str("NSFont")];
        let _: () = msg_send![attrs,setObject:color(col),forKey:&*NSString::from_str("NSColor")];
        attrs
    }
    pub fn measure(s: &str, size: u8) -> f32 {
        Canvas.text_width(s, size, true)
    }
    pub fn text_width(&mut self, s: &str, size: u8, bold: bool) -> f32 {
        unsafe {
            let bounds: NSSize = msg_send![&*NSString::from_str(s),sizeWithAttributes:Self::attrs(size,bold,0xff000000)];
            bounds.width.ceil() as f32
        }
    }
    pub fn label(
        &mut self,
        s: &str,
        x: f32,
        cy: f32,
        w: f32,
        size: u8,
        bold: bool,
        right: bool,
        col: u32,
    ) {
        unsafe {
            let attrs = Self::attrs(size, bold, col);
            let mut t = NSString::from_str(s);
            let mut bounds: NSSize = msg_send![&*t,sizeWithAttributes:attrs];
            if bounds.width > w as f64 {
                let mut offsets: Vec<_> = s.char_indices().map(|(i, _)| i).collect();
                offsets.push(s.len());
                let (mut lo, mut hi) = (0, offsets.len() - 1);
                while lo < hi {
                    let mid = (lo + hi).div_ceil(2);
                    let probe = NSString::from_str(&format!("{}…", &s[..offsets[mid]]));
                    let size: NSSize = msg_send![&*probe,sizeWithAttributes:attrs];
                    if size.width <= w as f64 {
                        lo = mid
                    } else {
                        hi = mid - 1
                    }
                }
                t = NSString::from_str(&format!("{}…", &s[..offsets[lo]]));
                bounds = msg_send![&*t,sizeWithAttributes:attrs];
            }
            let dx = if right {
                x + w - bounds.width as f32
            } else {
                x
            };
            let _: () = msg_send![&*t,drawAtPoint:point(dx,cy-bounds.height as f32/2.),withAttributes:attrs];
        }
    }
    pub fn center(&mut self, s: &str, x: f32, cy: f32, w: f32, size: u8, bold: bool, col: u32) {
        let inset = (w - self.text_width(s, size, bold)).max(0.) / 2.;
        self.label(s, x + inset, cy, w - inset, size, bold, false, col)
    }

    pub fn text(&mut self, s: &str, x: f32, y: f32, w: f32, size: u8, col: u32) {
        self.label(s, x, y, w, size, false, false, col)
    }
    pub fn end(&mut self, s: &str, x: f32, y: f32, w: f32, size: u8, col: u32) {
        self.label(s, x - w, y, w, size, false, true, col)
    }
    pub fn heading(&mut self, s: &str, y: f32) {
        self.label(s, 20., y, 148., 14, true, false, 0xfff6f7fa)
    }
}

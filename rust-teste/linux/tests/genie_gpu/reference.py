"""Independent CPU reading of shell/src/genio.rs, never product sample output.

Coordinates/curves use the source's f32 arithmetic. Raster texture interpolation
is computed in float64; fixed-function GL blend quantization is explicitly a
separate model (see diagnostics). The analytic half-pixel polygon edge models
the Linux adapter, not an undocumented DComposition SOFT-edge implementation.
"""
import math

import numpy as np

F = np.float32


def smooth(start, end, value):
    t = F(np.clip(F(F(value-start)/F(end-start)), F(0), F(1)))
    return F(F(t*t)*F(F(3)-F(F(2)*t)))


def ease(value):
    """Original anim.rs cubic Bezier, including Newton stopping criteria."""
    t = F(value)
    if t <= 0:
        return F(0)
    if t >= 1:
        return F(1)
    x1, y1, x2, y2 = map(F, (.25, .1, .25, 1))
    def component(u, a, b):
        v = F(1-u)
        return F(F(F(F(F(3)*v)*v)*u)*a + F(F(F(F(3)*v)*u)*u)*b + F(F(u*u)*u))
    def derivative(u):
        v = F(1-u)
        return F(F(F(F(3)*v)*v)*x1 + F(F(F(F(6)*v)*u)*F(x2-x1)) + F(F(F(3)*u)*u)*F(1-x2))
    u = t
    for _ in range(6):
        error, slope = F(component(u,x1,x2)-t), derivative(u)
        if abs(error) < 1e-4 or abs(slope) < 1e-6:
            break
        u = F(u-F(error/slope))
    if not 0 <= u <= 1 or abs(F(component(u,x1,x2)-t)) > 1e-3:
        lo, hi, u = F(0), F(1), t
        for _ in range(30):
            x = component(u,x1,x2)
            if abs(F(x-t)) < 1e-5:
                break
            if x < t:
                lo = u
            else:
                hi = u
            u = F(F(lo+hi)/F(2))
    return component(u,y1,y2)


def curve(values, elapsed_ms):
    """Source AddCubic coefficients, Catmull-Rom slopes and final End value."""
    values = np.asarray(values,dtype=np.float32)
    duration = F(.58)
    seconds = max(0,elapsed_ms/1000)
    if seconds >= float(duration):
        return values[-1]
    dt = F(duration/F(19))
    index = min(18,int(seconds/float(dt)))
    def slope(i):
        if i == 0:
            return F(F(values[1]-values[0])/dt)
        if i == 19:
            return F(F(values[-1]-values[-2])/dt)
        return F(F(values[i+1]-values[i-1])/F(F(2)*dt))
    p0,p1 = values[index],values[index+1]
    m0,m1 = slope(index),slope(index+1)
    delta = F(F(p1-p0)/dt)
    c = F(F(F(F(3)*delta)-F(F(2)*m0)-m1)/dt)
    d = F(F(F(m0+m1)-F(F(2)*delta))/F(dt*dt))
    t = F(seconds-index*float(dt))
    return F(p0+F(t*F(m0+F(t*F(c+F(t*d))))))


def width_levels(source, window_height):
    """Original half() bytewise ceil average; height never downsamples."""
    result = []
    n0 = min(110,max(24,int(window_height/6)))
    current = source
    for level in range(6):
        count = n0 if level == 0 else max(10,int(math.floor(float(F(F(n0)*F(F(.55)**level)))+.5)))
        averaged = current.copy()
        height = current.shape[0]
        y0 = 0
        for index in range(count):
            y1 = min(height,int(math.floor(float(F(F(F(index+1)*F(height))/F(count))+F(.5))))) if index+1<count else height
            if y1 > y0:
                total = current[y0:y1].astype(np.uint32).sum(axis=0)
                averaged[y0:y1] = ((total+(y1-y0)//2)//(y1-y0)).astype(np.uint8)
                y0 = y1
        result.append((current,averaged,count))
        if current.shape[1] < 24:
            break
        a = current[:,::2].astype(np.uint16)
        indices = np.minimum(np.arange(a.shape[1])*2+1,current.shape[1]-1)
        b = current[:,indices].astype(np.uint16)
        current = ((a+b+1)//2).astype(np.uint8)
    return result


def frame(metadata, levels):
    window = np.array(metadata["window"],np.float32)
    dock = np.array(metadata["dock_slot"],np.float32)
    origin = np.array(metadata["overlay_origin"],np.float32)
    elapsed = metadata["elapsed_ms"]
    restoring = metadata["direction"] == "Restore"
    progress = [F(1-ease(F(k)/F(19))) if restoring else ease(F(k)/F(19)) for k in range(20)]
    def edge(p,v):
        wh,sh = F(window[3]-window[1]),F(dock[3]-dock[1])
        funnel = smooth(F(0),F(.35),p)
        k = smooth(F(F(.05)+F(F(F(1)-v)*F(.35))),F(1),p)
        start = F(window[1]+F(v*wh))
        end = F(dock[1]+F(v*sh))
        y = F(start+F(F(end-start)*k))
        cc = smooth(window[1],dock[1],y) if F(dock[1]-window[1]) > 1 else F(1)
        horizontal = F(cc*funnel)
        return (F(window[0]+F(F(dock[0]-window[0])*horizontal)),
                F(window[2]+F(F(dock[2]-window[2])*horizontal)),y)
    result = []
    for level_index,(image,_,count) in enumerate(levels):
        height,width = map(F,image.shape[:2])
        strips = []
        for index in range(count):
            v0,v1 = F(F(index)/F(count)),F(F(index+1)/F(count))
            top,bottom = F(v0*height),F(v1*height)
            bh = F(bottom-top)
            matrix = np.zeros((20,7),np.float32)
            regular,average = np.zeros(20,np.float32),np.zeros(20,np.float32)
            low = False
            for knot,p in enumerate(progress):
                l0,r0,ya = edge(p,v0)
                l1,r1,yb = edge(p,v1)
                l0,r0,l1,r1 = [F(value-origin[0]) for value in (l0,r0,l1,r1)]
                ya,yb = F(ya-origin[1]),F(yb-origin[1])
                w1 = F(max(F(r1-l1),F(.05)))
                w0 = F(max(F(r0-l0),F(F(.3)*w1)))
                hh = F(F(w0-w1)/w1)
                b = F(F(l1-l0)+F(hh*l1))
                e = F(F(yb-ya)+F(hh*yb))
                matrix[knot] = [F(w0/width),F(b/bh),F(l0-F(F(b*top)/bh)),
                                F(e/bh),F(hh/bh),F(ya-F(F(e*top)/bh)),F(1-F(F(hh*top)/bh))]
                sx = F(F(F(w0+w1)/F(2))/width)
                sy = F(max(F(F(yb-ya)/bh),F(0)))
                average[knot] = smooth(F(.5),F(.65),sx) if level_index+1<len(levels) else F(1)
                regular[knot] = F(average[knot]*smooth(F(.3),F(.5),sy))
                low |= sy < F(.5)
            regular_opacity = curve(regular,elapsed) if np.any(regular<F(.999)) else F(1)
            average_opacity = (curve(average,elapsed) if np.any(average<F(.999)) else F(1)) if low else F(0)
            strips.append({"clip": [0,float(top),float(width),float(min(height,F(bottom+F(1))) if index+1<count else bottom)],
                           "matrix": [float(curve(matrix[:,column],elapsed)) for column in range(7)],
                           "regular": float(np.clip(regular_opacity,0,1)),
                           "average": float(np.clip(average_opacity,0,1))})
        result.append(strips)
    opacity = curve([F(1-smooth(F(.75),F(1),p)) for p in progress],elapsed)
    return result,float(np.clip(opacity,0,1))


def bilinear(image,x,y):
    """Normalized texture lookup: source pixel centers are at n + 0.5."""
    x,y = x-.5,y-.5
    ix,iy = np.floor(x).astype(np.int64),np.floor(y).astype(np.int64)
    fx,fy = x-ix,y-iy
    x0,x1 = np.clip(ix,0,image.shape[1]-1),np.clip(ix+1,0,image.shape[1]-1)
    y0,y1 = np.clip(iy,0,image.shape[0]-1),np.clip(iy+1,0,image.shape[0]-1)
    return ((image[y0,x0]*(1-fx[...,None])+image[y0,x1]*fx[...,None])*(1-fy[...,None])
            +(image[y1,x0]*(1-fx[...,None])+image[y1,x1]*fx[...,None])*fy[...,None])/255


def render(metadata,source,mode="correct"):
    if mode not in ("correct","no_lod","no_rowavg","no_overlap","per_strip_global"):
        raise ValueError(mode)
    levels = width_levels(source,metadata["window"][3]-metadata["window"][1])
    strips,opacity = frame(metadata,levels)
    width,height = metadata["canvas_size"]
    layer = np.zeros((height,width,4),np.float64)
    support = np.zeros((height,width),bool)
    boundary = np.zeros_like(support)
    reversed_count = 0
    drawn = 0
    for level_index in range(len(levels)-1,-1,-1):
        if mode == "no_lod" and level_index:
            continue
        regular,averaged,_ = levels[level_index]
        for strip in reversed(strips[level_index]):
            if strip["regular"] <= 0 and strip["average"] <= 0:
                continue
            a,b,c,d,e,f,g = strip["matrix"]
            left,top,right,bottom = strip["clip"]
            if mode == "no_overlap" and bottom < regular.shape[0]:
                bottom -= 1
            points = np.array([[(a*x+b*y+c)/(e*y+g),(d*y+f)/(e*y+g)]
                               for x,y in [(left,top),(right,top),(right,bottom),(left,bottom)]])
            relative = points-points[0]
            area = sum(np.cross(relative[i],relative[(i+1)%4]) for i in range(4))
            if abs(area) <= 1e-8:
                continue
            reversed_count += area < 0
            x0,y0 = np.maximum(np.floor(points.min(axis=0)-1),0).astype(int)
            x1,y1 = np.minimum(np.ceil(points.max(axis=0)+1),[width,height]).astype(int)
            if x1 <= x0 or y1 <= y0:
                continue
            xx,yy = np.meshgrid(np.arange(x0,x1)+.5,np.arange(y0,y1)+.5)
            distance = np.full(xx.shape,np.inf)
            for index in range(4):
                start,end = points[index],points[(index+1)%4]
                dx,dy = end-start
                length = math.hypot(dx,dy)
                if length <= 1e-10:
                    continue
                nx,ny = -dy/length*np.sign(area),dx/length*np.sign(area)
                distance = np.minimum(distance,nx*(xx-start[0])+ny*(yy-start[1]))
            coverage = np.clip(distance+.5,0,1)
            region = np.s_[y0:y1,x0:x1]
            support[region] |= coverage > 0
            boundary[region] |= (distance > -1.5)&(distance < 1.5)
            denominator = d-yy*e
            sy = np.divide(yy*g-f,denominator,out=np.zeros_like(yy),where=np.abs(denominator)>1e-10)
            sx = (xx*(e*sy+g)-b*sy-c)/a
            for image,alpha in ((averaged,strip["average"]),(regular,strip["regular"])):
                if image is averaged and mode == "no_rowavg":
                    continue
                if mode == "no_lod":
                    # Wrong renderer uses the original full-resolution surface
                    # at all widths instead of fading to lower-width levels.
                    alpha = 1 if image is regular else 0
                if alpha <= 0:
                    continue
                sample = bilinear(image.astype(np.float64),sx,sy)
                sample *= (coverage*alpha*(opacity if mode == "per_strip_global" else 1))[...,None]
                blended = sample+layer[region]*(1-sample[...,3:4])
                # Model one RGBA8 destination quantization after source-over.
                # Mesa may additionally quantize source/factors. Initial tests
                # stay strict and retain residuals instead of assuming a bound.
                layer[region] = np.floor(np.clip(blended,0,1)*255+.5)/255
                drawn += 1
    bg = np.broadcast_to(np.array(metadata["background"])/255,(height,width,4)).copy()
    combined = layer*(1 if mode == "per_strip_global" else opacity)
    output = np.floor(np.clip(combined+bg*(1-combined[...,3:4]),0,1)*255+.5).astype(np.uint8)
    density = metadata["density"]
    output[round(8*density):round(20*density),round(8*density):round(20*density)] = [255,0,255,255]
    marker = np.zeros_like(support)
    marker[round(7*density):round(21*density),round(7*density):round(21*density)] = True
    return {"rgba":output, "stable_mask":support&~boundary&~marker,
            "outside_mask":~support&~marker,
            "diagnostics":{"global_opacity":opacity,"levels":len(levels),"draws":drawn,
                "reversed_strips":int(reversed_count),"stable_pixels":int((support&~boundary&~marker).sum()),
                "mode":mode,"curve_arithmetic":"original float32 knots/cubic coefficients",
                "raster_arithmetic":"float64 inverse/bilinear; one nearest-half-up RGBA8 source-over quantizer per draw",
                "edge_scope":"Linux analytic half-pixel edge; excludes 1.5px strip boundaries from strict interior"}}

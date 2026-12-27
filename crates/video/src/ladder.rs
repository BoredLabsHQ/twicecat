//! The quality ladder: from a bitrate to the resolution and framerate of each layer
//! we send.
//!
//! A screen share drops framerate first (text must stay sharp); a camera drops
//! resolution first (motion must stay smooth).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Content {
    Screen,
    Camera,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    /// Constrained Baseline, the default.
    H264,
    /// Opt-in, where every receiver can decode it.
    Av1,
    /// libwebrtc's own encoder, without hardware.
    Vp8,
    /// libwebrtc's libvpx encoder, a choice in the advanced settings.
    Vp9,
}

/// Both sides are even.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
}

/// No layer goes above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Source {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// livekit-server forwards no more.
pub const MAX_LAYERS: usize = 3;

/// H.264 starting bitrates, by content, height and fps.
const LISTED: [(Content, u32, u32, u32); 10] = [
    (Content::Screen, 2160, 60, 20_000_000),
    (Content::Screen, 1440, 60, 12_000_000),
    (Content::Screen, 1080, 60, 8_000_000),
    (Content::Screen, 1080, 30, 4_000_000),
    (Content::Screen, 540, 15, 800_000),
    (Content::Camera, 2160, 60, 25_000_000),
    (Content::Camera, 1440, 60, 12_000_000),
    (Content::Camera, 1080, 60, 8_000_000),
    (Content::Camera, 720, 30, 1_700_000),
    (Content::Camera, 360, 30, 450_000),
];

/// The bitrate a layer of `height` (16:9) at `fps` needs. One not in `LISTED`
/// scales from the same content's nearest in pixel rate, by (pixel rate
/// ratio)^0.75: bits per pixel fall as the pixel rate grows.
pub fn bitrate_bps(content: Content, codec: Codec, height: u32, fps: u32) -> u32 {
    let h264 = LISTED
        .iter()
        .find(|(c, h, f, _)| *c == content && *h == height && *f == fps)
        .map(|(.., b)| f64::from(*b))
        .unwrap_or_else(|| {
            let rate = pixel_rate(height, fps);
            let (_, h, f, b) = LISTED
                .iter()
                .filter(|(c, ..)| *c == content)
                .min_by(|a, b| {
                    let d = |x: &(Content, u32, u32, u32)| (pixel_rate(x.1, x.2) / rate).ln().abs();
                    d(a).total_cmp(&d(b))
                })
                .expect("each content has listed values");
            f64::from(*b) * (rate / pixel_rate(*h, *f)).powf(0.75)
        });
    let factor = match codec {
        Codec::H264 => 1.0,
        Codec::Av1 => 0.6,
        // libwebrtc's VP8 needs about what H.264 does at these sizes.
        Codec::Vp8 => 1.0,
        // libvpx's own guidance is 30 to 40 % under VP8 at the same quality.
        Codec::Vp9 => 0.7,
    };
    // Rounded to 10 kb/s.
    ((h264 * factor / 10_000.0).round() * 10_000.0) as u32
}

fn pixel_rate(height: u32, fps: u32) -> f64 {
    let width = f64::from(height) * 16.0 / 9.0;
    width * f64::from(height) * f64::from(fps)
}

/// Keeps the source's aspect, both sides even.
fn sized(source: Source, height: u32) -> (u32, u32) {
    let height = height.min(source.height) & !1;
    let width =
        (u64::from(source.width) * u64::from(height) / u64::from(source.height.max(1))) as u32 & !1;
    (width.max(2), height.max(2))
}

/// The simulcast layers under `top`, top first, at most [`MAX_LAYERS`], each only
/// when smaller than the layer above it.
pub fn layers(content: Content, codec: Codec, source: Source, top: Layer) -> Vec<Layer> {
    let lower: [(u32, u32); 2] = match content {
        Content::Screen => [(1080, 30), (540, 15)],
        Content::Camera => [(720, 30), (360, 30)],
    };
    let mut out = vec![top];
    for (height, fps) in lower {
        let above = out[out.len() - 1];
        let fps = fps.min(source.fps);
        if height >= above.height || out.len() == MAX_LAYERS {
            continue;
        }
        let (width, height) = sized(source, height);
        out.push(Layer {
            width,
            height,
            fps,
            bitrate_bps: bitrate_bps(content, codec, height, fps),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEIGHTS: [u32; 7] = [2160, 1440, 1080, 720, 540, 360, 180];
    const RATES: [u32; 3] = [60, 30, 15];

    const UHD60: Source = Source {
        width: 3840,
        height: 2160,
        fps: 60,
    };

    #[test]
    fn listed_bitrates_are_the_plans() {
        for (content, h, f, b) in LISTED {
            assert_eq!(
                bitrate_bps(content, Codec::H264, h, f),
                b,
                "{content:?} {h}p{f}"
            );
        }
        assert_eq!(
            bitrate_bps(Content::Screen, Codec::Av1, 2160, 60),
            12_000_000
        );
    }

    #[test]
    fn estimated_bitrates_grow_with_size_and_rate() {
        for content in [Content::Screen, Content::Camera] {
            for f in RATES {
                let rates: Vec<u32> = HEIGHTS
                    .iter()
                    .map(|h| bitrate_bps(content, Codec::H264, *h, f))
                    .collect();
                assert!(
                    rates.windows(2).all(|w| w[0] > w[1]),
                    "{content:?} {f}: {rates:?}"
                );
            }
            for h in HEIGHTS {
                let rates: Vec<u32> = RATES
                    .iter()
                    .map(|f| bitrate_bps(content, Codec::H264, h, *f))
                    .collect();
                assert!(
                    rates.windows(2).all(|w| w[0] > w[1]),
                    "{content:?} {h}: {rates:?}"
                );
            }
        }
        // An estimate between listed values: 2160p30 screen, under 2160p60.
        let uhd30 = bitrate_bps(Content::Screen, Codec::H264, 2160, 30);
        assert!((10_000_000..14_000_000).contains(&uhd30), "{uhd30}");
    }

    /// The whole of `source`, as a top layer.
    fn whole(content: Content, source: Source) -> Layer {
        Layer {
            width: source.width,
            height: source.height,
            fps: source.fps,
            bitrate_bps: bitrate_bps(content, Codec::H264, source.height, source.fps),
        }
    }

    #[test]
    fn a_lower_layer_keeps_the_aspect_and_has_even_sides() {
        let source = Source {
            width: 2560,
            height: 1600,
            fps: 30,
        };
        assert_eq!(sized(source, 1440), (2304, 1440));
        let (w, h) = sized(source, 541);
        assert_eq!(h, 540);
        assert!(w.is_multiple_of(2));
        assert_eq!(sized(source, 2160), (2560, 1600), "never above the source");
    }

    #[test]
    fn simulcast_layers_follow_the_plan() {
        let top = whole(Content::Screen, UHD60);
        let screen = layers(Content::Screen, Codec::H264, UHD60, top);
        let shape: Vec<_> = screen
            .iter()
            .map(|l| (l.height, l.fps, l.bitrate_bps))
            .collect();
        assert_eq!(
            shape,
            [
                (2160, 60, 20_000_000),
                (1080, 30, 4_000_000),
                (540, 15, 800_000)
            ]
        );

        let top = whole(Content::Camera, UHD60);
        let camera = layers(Content::Camera, Codec::H264, UHD60, top);
        let shape: Vec<_> = camera
            .iter()
            .map(|l| (l.height, l.fps, l.bitrate_bps))
            .collect();
        assert_eq!(
            shape,
            [
                (2160, 60, 25_000_000),
                (720, 30, 1_700_000),
                (360, 30, 450_000)
            ]
        );

        // A 720p30 camera only gets the 360p layer below it.
        let source = Source {
            width: 1280,
            height: 720,
            fps: 30,
        };
        let top = whole(Content::Camera, source);
        let shape: Vec<_> = layers(Content::Camera, Codec::H264, source, top)
            .iter()
            .map(|l| (l.width, l.height, l.fps))
            .collect();
        assert_eq!(shape, [(1280, 720, 30), (640, 360, 30)]);
    }
}

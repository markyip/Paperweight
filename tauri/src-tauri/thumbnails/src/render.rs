use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::Foundation::{E_FAIL, E_OUTOFMEMORY};
use windows::Win32::Graphics::Gdi::{
    CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, IStream, CLSCTX_INPROC_SERVER, STREAM_SEEK_SET,
};
use windows::Win32::System::WinRT::{
    CreateRandomAccessStreamOverStream, CreateStreamOverRandomAccessStream, RoInitialize,
    RoUninitialize, BSOS_DEFAULT, RO_INIT_MULTITHREADED,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows_core::Result;

use crate::epub;

/// Refuse absurd cover images rather than decoding them.
const MAX_SIDE: u32 = 20_000;

/// Top-down premultiplied BGRA pixels.
pub struct Image {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

impl Image {
    pub fn into_hbitmap(self) -> Result<HBITMAP> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: self.w as i32,
                biHeight: -(self.h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            std::ptr::copy_nonoverlapping(self.px.as_ptr(), bits.cast(), self.px.len());
            Ok(bitmap)
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

pub fn thumbnail(bytes: Vec<u8>, cx: u32) -> Result<Image> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    if bytes.starts_with(b"PK") {
        let cover = epub::cover(&bytes).ok_or(E_FAIL)?;
        return decode(&mem_stream(&cover)?, cx);
    }
    pdf_page(&bytes, cx)
}

fn mem_stream(bytes: &[u8]) -> Result<IStream> {
    unsafe { SHCreateMemStream(Some(bytes)) }.ok_or_else(|| E_OUTOFMEMORY.into())
}

/// Largest size with the source's shape whose longer side is `cx`.
fn fit(w: f64, h: f64, cx: u32) -> (u32, u32) {
    let k = f64::from(cx) / w.max(h);
    let side = |v: f64| ((v * k).round() as u32).clamp(1, cx);
    (side(w), side(h))
}

fn pdf_page(bytes: &[u8], cx: u32) -> Result<Image> {
    let source: IRandomAccessStream =
        unsafe { CreateRandomAccessStreamOverStream(&mem_stream(bytes)?, BSOS_DEFAULT)? };
    // Password-protected files fail here and keep their ordinary icon.
    let doc = PdfDocument::LoadFromStreamAsync(&source)?.get()?;
    let page = doc.GetPage(0)?;
    let size = page.Size()?;
    if !(size.Width > 0.0 && size.Height > 0.0) {
        return Err(E_FAIL.into());
    }
    let (w, h) = fit(size.Width.into(), size.Height.into(), cx);
    let opts = PdfPageRenderOptions::new()?;
    opts.SetDestinationWidth(w)?;
    opts.SetDestinationHeight(h)?;
    let out = InMemoryRandomAccessStream::new()?;
    page.RenderWithOptionsToStreamAsync(&out, &opts)?.get()?;
    let stream: IStream = unsafe { CreateStreamOverRandomAccessStream(&out)? };
    unsafe { stream.Seek(0, STREAM_SEEK_SET, None)? };
    decode(&stream, cx)
}

fn decode(stream: &IStream, cx: u32) -> Result<Image> {
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let frame = wic
            .CreateDecoderFromStream(stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?
            .GetFrame(0)?;
        let (mut sw, mut sh) = (0, 0);
        frame.GetSize(&mut sw, &mut sh)?;
        if sw == 0 || sh == 0 || sw > MAX_SIDE || sh > MAX_SIDE {
            return Err(E_FAIL.into());
        }
        // Never enlarge: Explorer handles covers smaller than the request.
        let (w, h) = fit(sw.into(), sh.into(), cx.min(sw.max(sh)));
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut px = vec![0u8; w as usize * h as usize * 4];
        converter.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        Ok(Image { w, h, px })
    }
}

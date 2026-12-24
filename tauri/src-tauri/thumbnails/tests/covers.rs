//! Drives the DLL's COM entry points the way Explorer does.
#![cfg(windows)]

use std::io::{Cursor, Write};

use paperweight_thumbs::{DllCanUnloadNow, DllGetClassObject, CLSID_THUMBS};
use windows::Win32::Foundation::{S_FALSE, S_OK};
use windows::Win32::Graphics::Gdi::{DeleteObject, GetObjectW, BITMAP, HBITMAP};
use windows::Win32::System::Com::IClassFactory;
use windows::Win32::UI::Shell::PropertiesSystem::IInitializeWithStream;
use windows::Win32::UI::Shell::{IThumbnailProvider, SHCreateMemStream, WTS_ALPHATYPE};
use windows_core::Interface;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Width, height and centre pixel (B, G, R, A) of the thumbnail, or None.
fn thumb(bytes: &[u8], cx: u32) -> Option<(i32, i32, [u8; 4])> {
    unsafe {
        let mut raw = std::ptr::null_mut();
        DllGetClassObject(&CLSID_THUMBS, &IClassFactory::IID, &mut raw)
            .ok()
            .unwrap();
        let factory = IClassFactory::from_raw(raw);
        let init: IInitializeWithStream = factory.CreateInstance(None).unwrap();
        assert_eq!(DllCanUnloadNow(), S_FALSE);
        init.Initialize(&SHCreateMemStream(Some(bytes)).unwrap(), 0)
            .unwrap();
        let provider: IThumbnailProvider = init.cast().unwrap();
        let (mut bmp, mut alpha) = (HBITMAP::default(), WTS_ALPHATYPE::default());
        provider.GetThumbnail(cx, &mut bmp, &mut alpha).ok()?;
        let mut info = BITMAP::default();
        GetObjectW(
            bmp.into(),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut info as *mut BITMAP).cast()),
        );
        let mid = (info.bmHeight / 2 * info.bmWidthBytes + info.bmWidth / 2 * 4) as usize;
        let px = std::slice::from_raw_parts(info.bmBits.cast::<u8>().add(mid), 4);
        let out = (info.bmWidth, info.bmHeight, [px[0], px[1], px[2], px[3]]);
        let _ = DeleteObject(bmp.into());
        Some(out)
    }
}

/// One page, 200x100, filled red.
fn pdf() -> Vec<u8> {
    let body = "1 0 0 rg 0 0 200 100 re f";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()),
    ];
    let mut out = String::from("%PDF-1.4\n");
    let mut xref = String::from("xref\n0 5\n0000000000 65535 f \n");
    for (i, o) in objects.iter().enumerate() {
        xref += &format!("{:010} 00000 n \n", out.len());
        out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("{xref}trailer << /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF");
    out.into_bytes()
}

/// 24-bit BMP filled with one colour.
fn bmp(w: u32, h: u32, bgr: [u8; 3]) -> Vec<u8> {
    let row = (w * 3).div_ceil(4) * 4;
    let mut out = b"BM".to_vec();
    for v in [54 + row * h, 0, 54, 40, w, h] {
        out.extend(v.to_le_bytes());
    }
    out.extend([1, 0, 24, 0]);
    out.extend([0u8; 24]);
    for _ in 0..h {
        let line: Vec<u8> = bgr.iter().copied().cycle().take(w as usize * 3).collect();
        out.extend(&line);
        out.extend(vec![0; (row - w * 3) as usize]);
    }
    out
}

fn epub(meta: &str, item_props: &str, guide: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let opf = format!(
        r#"<!DOCTYPE package><package xmlns="http://www.idpf.org/2007/opf"><metadata>{meta}</metadata><manifest>
        <item id="other" href="img/other.bmp" media-type="image/bmp"/>
        <item id="pic" href="img/front%20art.bmp" media-type="image/bmp" {item_props}/>
        <item id="page" href="text/front.xhtml" media-type="application/xhtml+xml"/>
        <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
        </manifest><spine><itemref idref="ch1"/></spine>{guide}</package>"#
    );
    let files: [(&str, Vec<u8>); 6] = [
        ("META-INF/container.xml", br#"<container><rootfiles><rootfile full-path="OEBPS/c.opf"/></rootfiles></container>"#.to_vec()),
        ("OEBPS/c.opf", opf.into_bytes()),
        ("OEBPS/img/other.bmp", bmp(30, 30, [0, 0, 255])),
        ("OEBPS/img/front art.bmp", bmp(300, 400, [0, 255, 0])),
        ("OEBPS/text/front.xhtml", br#"<html><body>&nbsp;<img src="../img/front%20art.bmp"/></body></html>"#.to_vec()),
        ("OEBPS/text/ch1.xhtml", b"<html><body><p>text only</p></body></html>".to_vec()),
    ];
    for (name, data) in files {
        zip.start_file(name, opts).unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// One test, because the unload check needs no other live objects.
#[test]
fn covers() {
    let (w, h, px) = thumb(&pdf(), 256).expect("pdf");
    assert_eq!((w, h), (256, 128));
    assert_eq!(px, [0, 0, 255, 255], "red page");

    let green = Some((192, 256, [0, 255, 0, 255]));
    assert_eq!(thumb(&epub("", r#"properties="cover-image""#, ""), 256), green, "epub 3");
    assert_eq!(thumb(&epub(r#"<meta name="cover" content="pic"/>"#, "", ""), 256), green, "epub 2");
    let guide = r#"<guide><reference type="cover" href="text/front.xhtml"/></guide>"#;
    assert_eq!(thumb(&epub("", "", guide), 256), green, "guide page");
    assert_eq!(thumb(&epub("", "", ""), 256), None, "no cover");

    assert_eq!(thumb(b"%PDF-1.4 broken", 256), None);
    assert_eq!(thumb(b"PK\x03\x04 broken", 256), None);
    assert_eq!(thumb(b"", 256), None);
    assert_eq!(DllCanUnloadNow(), S_OK, "nothing left alive");
}

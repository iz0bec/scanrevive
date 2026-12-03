// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.
//! Documenti XML di eSCL: generazione delle risposte e lettura dei
//! `ScanSettings` (senza dipendenze XML: i documenti sono piccoli e piatti).

use crate::{ColorMode, ImageFormat, JobRequest, Region, ScannerInfo};

const NS: &str = r#"xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm""#;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Pollici → unità eSCL (1/300 di pollice).
fn units(inches: f64) -> u32 {
    (inches * 300.0).round().max(16.0) as u32
}

pub fn capabilities(info: &ScannerInfo) -> String {
    let resolutions: String = info
        .resolutions
        .iter()
        .map(|r| {
            format!(
                "<scan:DiscreteResolution><scan:XResolution>{r}</scan:XResolution><scan:YResolution>{r}</scan:YResolution></scan:DiscreteResolution>"
            )
        })
        .collect();
    let max_res = info.resolutions.iter().copied().max().unwrap_or(300);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScannerCapabilities {NS}>
<pwg:Version>2.63</pwg:Version>
<pwg:MakeAndModel>{model}</pwg:MakeAndModel>
<scan:Manufacturer>{maker}</scan:Manufacturer>
<pwg:SerialNumber>{uuid}</pwg:SerialNumber>
<scan:UUID>{uuid}</scan:UUID>
<scan:Platen><scan:PlatenInputCaps>
<scan:MinWidth>16</scan:MinWidth><scan:MaxWidth>{w}</scan:MaxWidth>
<scan:MinHeight>16</scan:MinHeight><scan:MaxHeight>{h}</scan:MaxHeight>
<scan:MaxScanRegions>1</scan:MaxScanRegions>
<scan:SettingProfiles><scan:SettingProfile>
<scan:ColorModes><scan:ColorMode>RGB24</scan:ColorMode><scan:ColorMode>Grayscale8</scan:ColorMode></scan:ColorModes>
<scan:DocumentFormats>
<pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><pwg:DocumentFormat>image/png</pwg:DocumentFormat>
<scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt><scan:DocumentFormatExt>image/png</scan:DocumentFormatExt>
</scan:DocumentFormats>
<scan:SupportedResolutions><scan:DiscreteResolutions>{resolutions}</scan:DiscreteResolutions></scan:SupportedResolutions>
<scan:ColorSpaces><scan:ColorSpace>sRGB</scan:ColorSpace></scan:ColorSpaces>
</scan:SettingProfile></scan:SettingProfiles>
<scan:SupportedIntents><scan:Intent>Photo</scan:Intent><scan:Intent>Preview</scan:Intent></scan:SupportedIntents>
<scan:MaxOpticalXResolution>{max_res}</scan:MaxOpticalXResolution>
<scan:MaxOpticalYResolution>{max_res}</scan:MaxOpticalYResolution>
</scan:PlatenInputCaps></scan:Platen>
</scan:ScannerCapabilities>"#,
        model = esc(&info.make_and_model),
        maker = esc(&info.manufacturer),
        uuid = esc(&info.uuid),
        w = units(info.area_inches.0),
        h = units(info.area_inches.1),
    )
}

pub struct JobInfo {
    pub id: String,
    pub age_secs: u64,
    pub state: &'static str,
    pub reason: &'static str,
    pub completed: u32,
    pub to_transfer: u32,
}

pub fn status(scanning: bool, jobs: &[JobInfo]) -> String {
    let jobs: String = jobs
        .iter()
        .map(|j| {
            format!(
                "<scan:JobInfo><pwg:JobUri>/eSCL/ScanJobs/{id}</pwg:JobUri><pwg:JobUuid>{id}</pwg:JobUuid>\
                 <scan:Age>{age}</scan:Age><pwg:ImagesCompleted>{c}</pwg:ImagesCompleted>\
                 <pwg:ImagesToTransfer>{t}</pwg:ImagesToTransfer><pwg:JobState>{s}</pwg:JobState>\
                 <pwg:JobStateReasons><pwg:JobStateReason>{r}</pwg:JobStateReason></pwg:JobStateReasons></scan:JobInfo>",
                id = j.id,
                age = j.age_secs,
                c = j.completed,
                t = j.to_transfer,
                s = j.state,
                r = j.reason,
            )
        })
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<scan:ScannerStatus {NS}><pwg:Version>2.63</pwg:Version><pwg:State>{state}</pwg:State><scan:Jobs>{jobs}</scan:Jobs></scan:ScannerStatus>"#,
        state = if scanning { "Processing" } else { "Idle" },
    )
}

/// Testo del primo elemento `name`, con qualunque prefisso di namespace.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let close = format!("{name}>");
    let mut from = 0;
    while let Some(i) = xml[from..].find(&close).map(|i| i + from) {
        from = i + close.len();
        let Some(lt) = xml[..i].rfind('<') else { continue };
        let prefix = &xml[lt + 1..i];
        let is_open_tag = prefix.is_empty() || (prefix.ends_with(':') && !prefix.contains(['/', ' ', '>']));
        if is_open_tag {
            let rest = &xml[from..];
            return Some(rest[..rest.find('<').unwrap_or(rest.len())].trim());
        }
    }
    None
}

fn num(xml: &str, name: &str) -> Option<f64> {
    tag(xml, name)?.parse().ok()
}

pub fn parse_scan_settings(xml: &str, area_inches: (f64, f64)) -> JobRequest {
    let dpi = num(xml, "XResolution").map(|v| v as u32).filter(|&v| v > 0).unwrap_or(300);
    let color = match tag(xml, "ColorMode") {
        Some(m) if m.starts_with("Grayscale") => ColorMode::Gray,
        Some(m) if m.starts_with("BlackAndWhite") => ColorMode::BlackWhite,
        _ => ColorMode::Color,
    };
    let format = match tag(xml, "DocumentFormatExt").or_else(|| tag(xml, "DocumentFormat")) {
        Some("image/png") => ImageFormat::Png,
        Some("image/tiff") => ImageFormat::Tiff,
        _ => ImageFormat::Jpeg,
    };
    let (aw, ah) = (area_inches.0 * 300.0, area_inches.1 * 300.0);
    let size_inches = match (num(xml, "Width"), num(xml, "Height")) {
        (Some(w), Some(h)) if w > 0.0 && h > 0.0 => ((w / 300.0).min(area_inches.0), (h / 300.0).min(area_inches.1)),
        _ => area_inches,
    };
    let region = match (num(xml, "Width"), num(xml, "Height")) {
        (Some(w), Some(h)) if aw > 0.0 && ah > 0.0 => {
            let r = Region {
                x: num(xml, "XOffset").unwrap_or(0.0) / aw,
                y: num(xml, "YOffset").unwrap_or(0.0) / ah,
                w: w / aw,
                h: h / ah,
            };
            // Area intera (con tolleranza di arrotondamento): nessun ritaglio.
            let whole = r.x <= 0.01 && r.y <= 0.01 && r.w >= 0.98 && r.h >= 0.98;
            (!whole).then_some(r)
        }
        _ => None,
    };
    JobRequest { dpi, size_inches, color, region, format }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_settings_with_any_prefix() {
        let x = r#"<scan:ScanSettings><pwg:ScanRegions><pwg:ScanRegion>
            <pwg:Height>150</pwg:Height><pwg:Width>300</pwg:Width><pwg:XOffset>150</pwg:XOffset><pwg:YOffset>0</pwg:YOffset>
            </pwg:ScanRegion></pwg:ScanRegions><scan:ColorMode>RGB24</scan:ColorMode>
            <scan:XResolution>600</scan:XResolution><scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt></scan:ScanSettings>"#;
        let r = parse_scan_settings(x, (2.0, 1.0));
        assert_eq!(r.dpi, 600);
        assert_eq!(r.color, ColorMode::Color);
        assert_eq!(r.format, ImageFormat::Jpeg);
        assert_eq!(r.region, Some(Region { x: 0.25, y: 0.0, w: 0.5, h: 0.5 }));
    }

    #[test]
    fn whole_area_means_no_region() {
        let x = "<Width>600</Width><Height>300</Height><XResolution>75</XResolution>";
        let r = parse_scan_settings(x, (2.0, 1.0));
        assert_eq!(r.region, None);
        assert_eq!(r.dpi, 75);
    }
}

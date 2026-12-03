// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Bartolomeo SANTORO <sbart64@iz0bec.info>
// Questo file fa parte di ScanRevive.

//! Backend finto: permette di sviluppare UI, post-elaborazione e OCR prima
//! (e senza) che lo scanner reale sia collegato.

use image::{DynamicImage, GrayImage, Luma};
use scan_core::*;

pub struct MockBackend;

impl ScannerBackend for MockBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Mock
    }

    fn list_devices(&self) -> Result<Vec<DeviceInfo>> {
        Ok(vec![mock_info()])
    }

    fn open(&self, id: &str) -> Result<Box<dyn ScannerDevice>> {
        if id != mock_info().id {
            return Err(ScanError::NotFound(id.into()));
        }
        Ok(Box::new(MockDevice { info: mock_info() }))
    }
}

fn mock_info() -> DeviceInfo {
    DeviceInfo {
        id: "mock:0".into(),
        name: "Scanner virtuale".into(),
        vendor: Some("Mock".into()),
        model: Some("Flatbed + ADF duplex".into()),
        backend: BackendKind::Mock,
    }
}

pub struct MockDevice {
    info: DeviceInfo,
}

impl ScannerDevice for MockDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn capabilities(&self) -> Result<Capabilities> {
        Ok(Capabilities {
            sources: vec![Source::Flatbed, Source::AdfSimplex, Source::AdfDuplex],
            resolutions_dpi: vec![75, 150, 200, 300, 600],
            color_modes: vec![ColorMode::BlackWhite, ColorMode::Gray, ColorMode::Color],
            max_area: AreaMm::A4,
            frame_sizes: vec![],
        })
    }

    fn scan(
        &mut self,
        settings: &ScanSettings,
        cancel: &CancelToken,
        on_event: &mut dyn FnMut(ScanEvent),
    ) -> Result<()> {
        let pages = match settings.source {
            Source::Flatbed | Source::Camera | Source::Film => 1,
            Source::AdfSimplex => 3,
            Source::AdfDuplex => 6,
        };
        let area = settings.area.unwrap_or(AreaMm::A4);
        on_event(ScanEvent::Started);
        for index in 0..pages {
            if cancel.is_cancelled() {
                return Err(ScanError::Cancelled);
            }
            on_event(ScanEvent::Progress { page: index, fraction: 0.0 });
            let image = synthetic_page(&area, settings.dpi, index);
            on_event(ScanEvent::Progress { page: index, fraction: 1.0 });
            on_event(ScanEvent::PageDone(Page { image, dpi: settings.dpi, index }));
        }
        on_event(ScanEvent::Finished { pages });
        Ok(())
    }
}

/// Pagina bianca con "righe di testo" grigie: abbastanza per testare
/// anteprime, ritaglio e raddrizzamento.
fn synthetic_page(area: &AreaMm, dpi: u32, index: usize) -> DynamicImage {
    let w = mm_to_px(area.width, dpi);
    let h = mm_to_px(area.height, dpi);
    let margin = mm_to_px(20.0, dpi);
    let line_h = mm_to_px(3.0, dpi).max(1);
    let gap = mm_to_px(5.0, dpi).max(1);
    let img = GrayImage::from_fn(w, h, |x, y| {
        let in_margins = x > margin && x < w - margin && y > margin && y < h - margin;
        let row = (y - margin.min(y)) / (line_h + gap);
        let in_line = (y - margin.min(y)) % (line_h + gap) < line_h;
        // lunghezza riga variabile per pagina e riga
        let line_end = w - margin - ((row as usize * 37 + index * 53) % 7) as u32 * (w / 20);
        if in_margins && in_line && x < line_end {
            Luma([60])
        } else {
            Luma([250])
        }
    });
    DynamicImage::ImageLuma8(img)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplex_produces_six_pages_of_a4_size() {
        let mut dev = MockBackend.open("mock:0").unwrap();
        let settings = ScanSettings { source: Source::AdfDuplex, dpi: 100, ..Default::default() };
        let mut pages = Vec::new();
        dev.scan(&settings, &CancelToken::default(), &mut |e| {
            if let ScanEvent::PageDone(p) = e {
                pages.push(p)
            }
        })
        .unwrap();
        assert_eq!(pages.len(), 6);
        assert_eq!(pages[0].image.width(), mm_to_px(210.0, 100));
    }

    #[test]
    fn cancel_stops_scan() {
        let mut dev = MockBackend.open("mock:0").unwrap();
        let cancel = CancelToken::default();
        cancel.cancel();
        let r = dev.scan(&ScanSettings::default(), &cancel, &mut |_| {});
        assert!(matches!(r, Err(ScanError::Cancelled)));
    }
}

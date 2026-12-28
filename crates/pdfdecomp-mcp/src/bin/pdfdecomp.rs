use std::path::PathBuf;
use std::time::Instant;

use clap::{Parser, Subcommand};
use pdfdecomp_core::patcher::PatchOptions;
use pdfdecomp_core::pipeline::DocumentSession;
use serde_json::json;

#[derive(Parser, Debug)]
#[command(name = "pdfdecomp", version, about = "PdfDecomp surgical PDF reverse-typesetting CLI")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Inspect document summary and editable semantic blocks.
    Inspect {
        pdf: PathBuf,
        #[arg(long)]
        blocks: bool,
    },
    /// Extract the full DocumentIR as JSON.
    Extract {
        pdf: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Extract cross-page semantic links.
    Links { pdf: PathBuf },
    /// Render-facing page payload (glyphs, vector paths, images).
    RenderData {
        pdf: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Surgically replace a block's text and write an incremental PDF.
    Replace {
        pdf: PathBuf,
        block_id: u64,
        new_text: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        no_preserve_layout: bool,
        #[arg(long)]
        no_fallback: bool,
        #[arg(long)]
        no_refresh: bool,
        #[arg(long)]
        allow_overflow_shift: bool,
    },
    /// Measure parse and edit latency.
    Bench {
        pdf: PathBuf,
        #[arg(long, default_value_t = 5)]
        iterations: usize,
        #[arg(long)]
        block_id: Option<u64>,
        #[arg(long, default_value = "局部流式重排测试")]
        text: String,
    },
    /// Replace the largest image XObject on a page with a PNG (scanned edits).
    ReplaceImage {
        pdf: PathBuf,
        page: u32,
        png: PathBuf,
        out: PathBuf,
    },
    /// Rasterize a PDF page with hayro to PNG.
    RenderPage {
        pdf: PathBuf,
        page: u32,
        #[arg(long, default_value_t = 1.5)]
        scale: f32,
        #[arg(long)]
        out: PathBuf,
    },
    /// Run the ASCII template OCR on a PNG.
    Ocr {
        png: PathBuf,
        #[arg(long, default_value_t = 28.0)]
        font_size: f32,
    },
    /// Run the scanned-page OCR/inpainting pipeline on a PNG.
    ScanEdit {
        png: PathBuf,
        #[arg(long)]
        bbox: String,
        #[arg(long)]
        text: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 28.0)]
        font_size: f32,
    },
}

fn main() {
    if let Err(err) = run() {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Inspect { pdf, blocks } => {
            let session = DocumentSession::open_path(&pdf)?;
            let summary = session.summary();
            if blocks {
                let payload = json!({
                    "summary": summary,
                    "blocks": session.inspect_blocks(),
                });
                println!("{}", serde_json::to_string_pretty(&payload)?);
            } else {
                println!("{}", serde_json::to_string_pretty(&summary)?);
            }
        }
        Commands::Extract { pdf, out } => {
            let session = DocumentSession::open_path(&pdf)?;
            let json = serde_json::to_string_pretty(&session.ir)?;
            if let Some(path) = out {
                std::fs::write(path, json)?;
            } else {
                println!("{json}");
            }
        }
        Commands::Links { pdf } => {
            let session = DocumentSession::open_path(&pdf)?;
            println!("{}", serde_json::to_string_pretty(session.links())?);
        }
        Commands::RenderData { pdf, out } => {
            let session = DocumentSession::open_path(&pdf)?;
            let json = serde_json::to_string(&session.render_data())?;
            if let Some(path) = out {
                std::fs::write(path, json)?;
            } else {
                println!("{json}");
            }
        }
        Commands::Replace {
            pdf,
            block_id,
            new_text,
            out,
            no_preserve_layout,
            no_fallback,
            no_refresh,
            allow_overflow_shift,
        } => {
            let mut session = DocumentSession::open_path(&pdf)?;
            let options = PatchOptions {
                preserve_layout: !no_preserve_layout,
                allow_fallback: !no_fallback,
                refresh_ir: !no_refresh,
                allow_overflow_shift,
            };
            let started = Instant::now();
            let outcome = session.replace_text(block_id, &new_text, &options)?;
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            std::fs::write(&out, &outcome.output_bytes)?;
            let payload = json!({
                "output": out,
                "output_bytes": outcome.output_bytes.len(),
                "elapsed_ms": elapsed_ms,
                "record": outcome.record,
                "fallback_font_used": outcome.fallback_font_used,
                "tz_scale": outcome.tz_scale,
                "shifted_blocks": outcome.shifted_blocks,
                "gap_adjustments": outcome.gap_adjustments,
                "font_scale": outcome.font_scale,
                "overflow_tier": outcome.overflow_tier,
                "overflow_pt": outcome.overflow_pt,
                "reflow": {
                    "engine": outcome.reflow.engine,
                    "line_count": outcome.reflow.line_count,
                    "width": outcome.reflow.width,
                    "height": outcome.reflow.height,
                    "overflow": outcome.reflow.overflow,
                }
            });
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        Commands::Bench {
            pdf,
            iterations,
            block_id,
            text,
        } => {
            let bytes = std::fs::read(&pdf)?;
            let mut parse_times = Vec::new();
            let mut ir = None;
            for _ in 0..iterations {
                let t = Instant::now();
                let parsed = pdfdecomp_core::open_document(&bytes)?;
                parse_times.push(t.elapsed().as_secs_f64() * 1000.0);
                ir = Some(parsed);
            }
            let mut ir = ir.unwrap();
            let target = block_id.or_else(|| {
                ir.pages
                    .iter()
                    .flat_map(|p| p.layout_regions.iter())
                    .flat_map(|r| r.blocks.iter())
                    .find(|b| b.is_editable)
                    .map(|b| b.id)
            });
            let mut edit_times = Vec::new();
            if let Some(id) = target {
                for _ in 0..iterations {
                    let t = Instant::now();
                    let options = PatchOptions {
                        refresh_ir: false,
                        ..Default::default()
                    };
                    let _ = pdfdecomp_core::patcher::fluid_replace_text(&mut ir, id, &text, &options)?;
                    edit_times.push(t.elapsed().as_secs_f64() * 1000.0);
                }
            }
            let avg = |v: &[f64]| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "pages": ir.page_count,
                    "parse_ms_avg": avg(&parse_times),
                    "parse_ms_min": parse_times.iter().cloned().fold(f64::INFINITY, f64::min),
                    "parse_ms_max": parse_times.iter().cloned().fold(0.0, f64::max),
                    "edit_ms_avg": avg(&edit_times),
                    "edit_ms_min": edit_times.iter().cloned().fold(f64::INFINITY, f64::min),
                    "edit_ms_max": edit_times.iter().cloned().fold(0.0, f64::max),
                }))?
            );
        }
        Commands::ReplaceImage { pdf, page, png, out } => {
            let mut session = DocumentSession::open_path(&pdf)?;
            let img = image::open(&png)?.to_rgb8();
            session.replace_page_image(page, img.as_raw(), img.width(), img.height())?;
            std::fs::write(&out, session.output_bytes())?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "out": out,
                    "output_bytes": session.output_bytes().len(),
                    "width": img.width(),
                    "height": img.height(),
                    "summary": session.summary(),
                }))?
            );
        }
        Commands::RenderPage { pdf, page, scale, out } => {
            let bytes = std::fs::read(&pdf)?;
            let png = pdfdecomp_core::render::render_page_png(&bytes, page as usize, scale)?;
            std::fs::write(&out, &png)?;
            println!("{}", json!({"output": out, "bytes": png.len(), "page": page, "scale": scale}));
        }
        Commands::Ocr { png, font_size } => {
            let img = image::open(&png)?.to_rgb8();
            let boxes = pdfdecomp_core::scanner::recognize_page_ascii(
                img.as_raw(),
                img.width(),
                img.height(),
                pdfdecomp_core::font::FALLBACK_SANS_BYTES,
                font_size,
            )?;
            let payload: Vec<serde_json::Value> = boxes
                .into_iter()
                .map(|b| {
                    json!({
                        "x0": b.x0, "y0": b.y0, "x1": b.x1, "y1": b.y1,
                        "text": b.text, "angle_deg": b.angle_deg, "ink_rgb": b.ink_rgb,
                    })
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&payload)?);
        }
        Commands::ScanEdit {
            png,
            bbox,
            text,
            out,
            font_size,
        } => {
            let img = image::open(&png)?.to_rgb8();
            let parts: Vec<u32> = bbox
                .split(',')
                .map(|s| s.trim().parse::<u32>())
                .collect::<Result<Vec<_>, _>>()?;
            if parts.len() != 4 {
                return Err("bbox must be x0,y0,x1,y1".into());
            }
            let font_bytes = pdfdecomp_core::font::FALLBACK_SANS_BYTES;
            let result = pdfdecomp_core::scanner::edit_scanned_region(
                img.as_raw(),
                img.width(),
                img.height(),
                (parts[0], parts[1], parts[2], parts[3]),
                &text,
                font_bytes,
                font_size,
                [25, 25, 25],
            )?;
            let out_img = image::RgbImage::from_raw(result.width, result.height, result.image_rgb)
                .ok_or("failed to build output image")?;
            out_img.save(&out)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({
                    "out": out,
                    "inpainted_pixels": result.inpainted_pixels,
                    "bbox": result.text_bbox_px,
                }))?
            );
        }
    }
    Ok(())
}

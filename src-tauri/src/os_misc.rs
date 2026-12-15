use base64::{engine::general_purpose::STANDARD, Engine};
use tauri::AppHandle;
use tauri_plugin_clipboard_manager::ClipboardExt;

pub async fn copy_image_to_clipboard(app: &AppHandle, src: &str) -> Result<(), String> {
    let bytes = if src.starts_with("data:") {
        let b64 = src.split(',').nth(1).unwrap_or("");
        STANDARD.decode(b64).map_err(|e| e.to_string())?
    } else if src.starts_with("http://")
        || src.starts_with("https://")
        || src.starts_with("mf-asset:")
    {
        let url = if is_asset_url(src) {
            decode_asset_path(src)?
        } else {
            return Err("Blocked URL scheme".into());
        };
        std::fs::read(&url).map_err(|e| e.to_string())?
    } else {
        return Err("Blocked URL scheme".into());
    };
    use tauri::image::Image;
    let rgba = image::load_from_memory(bytes.as_slice())
        .map(|img| img.to_rgba8())
        .map_err(|e| e.to_string())?;
    let w = rgba.width();
    let h = rgba.height();
    let raw = rgba.into_raw();
    app.clipboard()
        .write_image(&Image::new(raw.as_slice(), w, h))
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn is_asset_url(src: &str) -> bool {
    src.starts_with("mf-asset:") || src.contains("//mf-asset.localhost/")
}

pub fn decode_asset_path(url: &str) -> Result<String, String> {
    let path = ["mf-asset://local", "http://mf-asset.localhost/local", "https://mf-asset.localhost/local"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .unwrap_or("");
    // 去掉可能的查询串（如 ?v=mtime）
    let path = path.split(['?', '#']).next().unwrap_or("");
    let decoded: String = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            urlencoding::decode(seg)
                .map(|c| c.into_owned())
                .unwrap_or_else(|_| seg.to_string())
        })
        .collect::<Vec<_>>()
        .join("/");
    #[cfg(windows)]
    {
        return Ok(decoded);
    }
    #[cfg(not(windows))]
    {
        Ok(format!("/{}", decoded))
    }
}

pub async fn file_icon_data_url(path: &str) -> Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        let escaped = path.replace('\\', "\\\\").replace('\'', "\\'");
        let script = format!(
            r#"(function () {{
  ObjC.import('AppKit');
  ObjC.import('QuickLook');
  function pngFromImage(img) {{
    try {{
      var tiff = img.TIFFRepresentation;
      if (!tiff) return null;
      var rep = $.NSBitmapImageRep.imageRepWithData(tiff);
      if (!rep) return null;
      var props = $.NSDictionary.dictionary;
      try {{
        return rep.representationUsingTypeProperties($.NSBitmapImageFileTypePNG, props);
      }} catch (e) {{
        return rep.representationUsingType_properties($.NSBitmapImageFileTypePNG, props);
      }}
    }} catch (e) {{
      return null;
    }}
  }}
  var p = $('{escaped}');
  var size = 256;
  var img = null;
  try {{
    var url = $.NSURL.fileURLWithPath(p);
    var cg = $.QLThumbnailImageCreate($.kCFAllocatorDefault, url, {{width:size,height:size}}, null);
    if (cg) img = $.NSImage.alloc.initWithCGImageSize(cg, {{width:size,height:size}});
    if (img && !pngFromImage(img)) img = null;
  }} catch (e) {{}}
  if (!img) {{
    img = $.NSWorkspace.sharedWorkspace.iconForFile(p);
    img.setSize({{width:size,height:size}});
  }}
  var png = pngFromImage(img);
  if (!png) return '';
  return $.NSData.dataWithData(png).base64EncodedStringWithOptions(0).js;
}})();"#
        );
        let out = Command::new("/usr/bin/osascript")
            .args(["-l", "JavaScript", "-e", &script])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Ok(None);
        }
        let b64 = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if b64.is_empty() {
            return Ok(None);
        }
        return Ok(Some(format!("data:image/png;base64,{b64}")));
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // Keep the untrusted path out of the script source.
        let out = std::process::Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .env("MARKFLOW_ICON_PATH", path)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                r#"
                Add-Type -AssemblyName System.Drawing
                $icon=[Drawing.Icon]::ExtractAssociatedIcon($env:MARKFLOW_ICON_PATH)
                if ($icon) {
                    $buf=New-Object IO.MemoryStream
                    $icon.ToBitmap().Save($buf,[Drawing.Imaging.ImageFormat]::Png)
                    [Convert]::ToBase64String($buf.ToArray())
                }"#,
            ])
            .output()
            .map_err(|e| e.to_string())?;
        let icon = String::from_utf8_lossy(&out.stdout);
        return Ok((out.status.success() && !icon.trim().is_empty())
            .then(|| format!("data:image/png;base64,{}", icon.trim())));
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(out) = std::process::Command::new("xdg-mime")
            .args(["query", "filetype", path])
            .output()
        else {
            return Ok(None);
        };
        let name = String::from_utf8_lossy(&out.stdout)
            .trim()
            .replace('/', "-");
        if !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_+.".contains(c))
        {
            let generic = format!(
                "{}-x-generic",
                name.split('-').next().unwrap_or("application")
            );
            for name in [name.as_str(), generic.as_str(), "application-x-generic"] {
                for theme in ["Adwaita", "hicolor", "gnome"] {
                    for size in [128, 64, 48, 32] {
                        let file =
                            format!("/usr/share/icons/{theme}/{size}x{size}/mimetypes/{name}.png");
                        if let Ok(bytes) = std::fs::read(file) {
                            return Ok(Some(format!(
                                "data:image/png;base64,{}",
                                STANDARD.encode(bytes)
                            )));
                        }
                    }
                }
            }
        }
        Ok(None)
    }
}

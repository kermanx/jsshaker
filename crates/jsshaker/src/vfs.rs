use std::{
  collections::HashMap,
  fs,
  io::{self, ErrorKind},
  path::{Component, Path, PathBuf},
};

pub trait Vfs {
  /// Returns a module path, `Ok(None)` for an external module, or an error if resolution failed.
  fn resolve_module(&self, importer: &str, specifier: &str) -> io::Result<Option<String>>;

  /// Reads a module from a path returned by this filesystem or provided as the entry point.
  fn read_file(&self, path: &str) -> io::Result<String>;
}

pub struct StdFs;

impl Vfs for StdFs {
  fn resolve_module(&self, importer: &str, specifier: &str) -> io::Result<Option<String>> {
    let path = if is_relative_specifier(specifier) {
      relative_path(importer, specifier)
    } else if let Some(root_relative) = specifier.strip_prefix('/').filter(|p| !p.starts_with('/'))
    {
      // A single leading slash refers to the working directory.
      let root_relative = Path::new(root_relative);
      if root_relative.has_root()
        || matches!(root_relative.components().next(), Some(Component::Prefix(_)))
      {
        return Err(io::Error::new(ErrorKind::InvalidInput, "Invalid root-relative module path"));
      }
      std::env::current_dir()?.join(root_relative)
    } else {
      return Ok(None);
    };

    resolve_file(importer, specifier, &path, |path| match fs::metadata(path) {
      Ok(metadata) => Ok(metadata.is_file()),
      Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
      Err(error) => Err(error),
    })
    .map(Some)
  }

  fn read_file(&self, path: &str) -> io::Result<String> {
    validate_path(path)?;
    let metadata = fs::metadata(path)?;
    if metadata.is_dir() {
      return Err(io::Error::new(
        ErrorKind::IsADirectory,
        format!("Module path {path:?} is a directory"),
      ));
    }
    if !metadata.is_file() {
      return Err(io::Error::new(
        ErrorKind::InvalidInput,
        format!("Module path {path:?} is not a regular file"),
      ));
    }
    fs::read_to_string(path)
  }
}

pub struct SingleFileFs(pub String);

impl SingleFileFs {
  #[cfg(windows)]
  pub const ENTRY_PATH: &'static str = "\\entry.js";
  #[cfg(not(windows))]
  pub const ENTRY_PATH: &'static str = "/entry.js";
}

impl Vfs for SingleFileFs {
  fn resolve_module(&self, _importer: &str, _specifier: &str) -> io::Result<Option<String>> {
    Ok(None)
  }

  fn read_file(&self, path: &str) -> io::Result<String> {
    if path == Self::ENTRY_PATH {
      Ok(self.0.clone())
    } else {
      Err(io::Error::new(ErrorKind::NotFound, format!("Module path {path:?} was not found")))
    }
  }
}

pub struct MultiModuleFs(pub HashMap<String, String>);

impl MultiModuleFs {
  fn source(&self, path: &str) -> Option<&String> {
    self.0.get(path).or_else(|| {
      let normalized = normalize_path::normalize_str(path);
      let source = self.0.get(&normalized);
      #[cfg(windows)]
      let source = source.or_else(|| self.0.get(&normalized.replace('\\', "/")));
      source
    })
  }
}

impl Vfs for MultiModuleFs {
  fn resolve_module(&self, importer: &str, specifier: &str) -> io::Result<Option<String>> {
    if !is_relative_specifier(specifier) {
      return Ok(None);
    }

    resolve_file(importer, specifier, &relative_path(importer, specifier), |path| {
      Ok(self.source(path_as_str(path)?).is_some())
    })
    .map(Some)
  }

  fn read_file(&self, path: &str) -> io::Result<String> {
    validate_path(path)?;
    self.source(path).cloned().ok_or_else(|| {
      io::Error::new(ErrorKind::NotFound, format!("Module path {path:?} was not found"))
    })
  }
}

fn is_relative_specifier(specifier: &str) -> bool {
  matches!(specifier.split(std::path::is_separator).next(), Some("." | ".."))
}

fn relative_path(importer: &str, specifier: &str) -> PathBuf {
  let mut path = PathBuf::from(importer);
  path.pop();
  path.join(specifier)
}

fn resolve_file(
  importer: &str,
  specifier: &str,
  path: &Path,
  is_file: impl Fn(&Path) -> io::Result<bool>,
) -> io::Result<String> {
  validate_path(specifier)?;
  // A colon in a relative Windows path can be interpreted as a drive prefix or a stream.
  if cfg!(windows) && specifier.contains(':') {
    return Err(io::Error::new(
      ErrorKind::InvalidInput,
      format!("Invalid module path {specifier:?}"),
    ));
  }
  if matches!(specifier.rsplit(std::path::is_separator).next(), Some("" | "." | "..")) {
    return Err(io::Error::new(
      ErrorKind::IsADirectory,
      format!("Module path {specifier:?} names a directory"),
    ));
  }

  let path = normalize_path::normalize(path);
  if is_file(&path)? {
    return Ok(path_as_str(&path)?.to_owned());
  }
  if path.extension().is_none() {
    for extension in ["js", "mjs", "cjs"] {
      let candidate = path.with_extension(extension);
      if is_file(&candidate)? {
        return Ok(path_as_str(&candidate)?.to_owned());
      }
    }
  }
  Err(io::Error::new(
    ErrorKind::NotFound,
    format!("Cannot resolve module {specifier:?} from {importer:?}"),
  ))
}

fn validate_path(path: &str) -> io::Result<()> {
  if path.is_empty() || path.contains('\0') {
    return Err(io::Error::new(ErrorKind::InvalidInput, format!("Invalid module path {path:?}")));
  }
  Ok(())
}

fn path_as_str(path: &Path) -> io::Result<&str> {
  path.to_str().ok_or_else(|| {
    io::Error::new(ErrorKind::InvalidData, format!("Module path {path:?} is not UTF-8"))
  })
}

// Credit: https://github.com/rust-lang/rfcs/issues/2208#issuecomment-342679694
pub mod normalize_path {
  use std::path::{Component, Path, PathBuf};

  pub fn normalize_str(p: &str) -> String {
    normalize(Path::new(p)).to_string_lossy().into_owned()
  }

  pub fn normalize(p: &Path) -> PathBuf {
    let mut stack = Vec::new();
    for component in p.components() {
      match component {
        Component::CurDir => {}
        Component::ParentDir => match stack.last() {
          Some(Component::Normal(_)) => {
            stack.pop();
          }
          Some(Component::RootDir) => {}
          _ => stack.push(component),
        },
        _ => stack.push(component),
      }
    }

    if stack.is_empty() { PathBuf::from(".") } else { stack.iter().collect() }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn finds_exact_modules_and_extensionless_imports() -> io::Result<()> {
    // Use slash-separated keys as supplied by JavaScript callers on all platforms.
    let fs = MultiModuleFs(HashMap::from([
      ("src/exact".into(), "exact".into()),
      ("src/exact.js".into(), "fallback".into()),
      ("src/dep.js".into(), "js".into()),
      ("src/dep.mjs".into(), "mjs".into()),
      ("src/dep.cjs".into(), "cjs".into()),
      ("src/esm.mjs".into(), "esm".into()),
      ("src/common.cjs".into(), "common".into()),
    ]));
    let importer = "src/project/entry.js";
    for (specifier, pathname, source) in [
      ("../exact", "src/exact", "exact"),
      ("../nested/../dep", "src/dep.js", "js"),
      ("../dep.mjs", "src/dep.mjs", "mjs"),
      ("../dep.cjs", "src/dep.cjs", "cjs"),
      ("../esm", "src/esm.mjs", "esm"),
      ("../common", "src/common.cjs", "common"),
    ] {
      let path = normalize_path::normalize_str(pathname);
      assert_eq!(fs.resolve_module(importer, specifier)?, Some(path.clone()));
      assert_eq!(fs.read_file(&path)?, source);
    }
    for specifier in ["../missing", "../dep.jsx", "../dep.js/"] {
      assert!(fs.resolve_module(importer, specifier).is_err());
    }
    assert!(
      matches!(fs.read_file("missing.js"), Err(error) if error.kind() == ErrorKind::NotFound)
    );
    Ok(())
  }

  #[test]
  fn leaves_external_and_single_file_imports_unresolved() -> io::Result<()> {
    let virtual_fs = MultiModuleFs(HashMap::new());
    for fs in [&StdFs as &dyn Vfs, &virtual_fs] {
      for specifier in ["pkg", "@scope/pkg", "node:fs", "https://host/pkg", "//host/pkg", ".pkg"] {
        assert_eq!(fs.resolve_module("entry.js", specifier)?, None);
      }
      assert!(
        matches!(fs.resolve_module("entry.js", "./mod\0.js"), Err(error) if error.kind() == ErrorKind::InvalidInput)
      );
    }
    assert_eq!(virtual_fs.resolve_module("entry.js", "/dep.js")?, None);

    let single = SingleFileFs("export {};".into());
    assert_eq!(single.resolve_module(SingleFileFs::ENTRY_PATH, "./missing.js")?, None);
    assert_eq!(single.read_file(SingleFileFs::ENTRY_PATH)?, "export {};");
    assert!(
      matches!(single.read_file("missing.js"), Err(error) if error.kind() == ErrorKind::NotFound)
    );
    Ok(())
  }

  #[test]
  fn disk_resolution_uses_files_and_reports_io_errors() -> io::Result<()> {
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);
    impl Drop for TempDir {
      fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
      }
    }

    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?;
    let path = std::env::temp_dir().join(format!(
      "jsshaker-vfs-{}-{}",
      std::process::id(),
      timestamp.as_nanos()
    ));
    fs::create_dir(&path)?;
    let dir = TempDir(path);
    fs::create_dir(dir.0.join("folder"))?;
    fs::create_dir(dir.0.join("dep"))?;
    fs::write(dir.0.join("dep.js"), "export {};")?;
    fs::write(dir.0.join("invalid.js"), [0xFF])?;

    let importer = dir.0.join("entry.js");
    let importer = path_as_str(&importer)?;
    let expected = dir.0.join("dep.js");
    let expected = normalize_path::normalize_str(path_as_str(&expected)?);
    assert_eq!(StdFs.resolve_module(importer, "./nested/../dep")?, Some(expected.clone()));
    assert_eq!(StdFs.read_file(&expected)?, "export {};");
    for specifier in ["./folder", "./missing", "./dep.jsx"] {
      assert!(
        matches!(StdFs.resolve_module(importer, specifier), Err(error) if error.kind() == ErrorKind::NotFound)
      );
    }
    assert!(
      matches!(StdFs.resolve_module(importer, "./dep/"), Err(error) if error.kind() == ErrorKind::IsADirectory)
    );
    assert!(
      matches!(StdFs.read_file(path_as_str(&dir.0.join("folder"))?), Err(error) if error.kind() == ErrorKind::IsADirectory)
    );
    assert!(
      matches!(StdFs.read_file(path_as_str(&dir.0.join("missing"))?), Err(error) if error.kind() == ErrorKind::NotFound)
    );
    assert!(
      matches!(StdFs.read_file(path_as_str(&dir.0.join("invalid.js"))?), Err(error) if error.kind() == ErrorKind::InvalidData)
    );
    Ok(())
  }
}

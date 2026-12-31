use std::{
  borrow::Cow,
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

  /// Candidate paths for an unknown dynamic import. An empty slice means
  /// no static pattern. Filesystems without a finite module index can opt out.
  fn dynamic_import_candidates(&self, _importer: &str, _quasis: &[&str]) -> Vec<String> {
    Vec::new()
  }
}

pub struct StdFs;

impl Vfs for StdFs {
  fn resolve_module(&self, importer: &str, specifier: &str) -> io::Result<Option<String>> {
    if !(is_relative_specifier(specifier)
      || specifier.starts_with('/') && !specifier.starts_with("//"))
    {
      return Ok(None);
    }
    // The entry path is a filename, but its imports are URL references.
    let name = decode_path(url_path(specifier))?;
    let path = if let Some(root_relative) = name.strip_prefix('/') {
      // A single leading slash refers to the working directory.
      let root_relative = Path::new(root_relative);
      if root_relative.has_root()
        || matches!(root_relative.components().next(), Some(Component::Prefix(_)))
      {
        return Err(io::Error::new(ErrorKind::InvalidInput, "Invalid root-relative module path"));
      }
      if Path::new(importer).is_absolute() {
        std::env::current_dir()?.join(root_relative)
      } else {
        root_relative.to_owned()
      }
    } else {
      relative_path(importer, &name)
    };

    resolve_file(importer, &name, &path, |path| match fs::metadata(path) {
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
  pub fn new(sources: HashMap<String, String>) -> io::Result<Self> {
    let mut files = HashMap::with_capacity(sources.len());
    for (path, source) in sources {
      validate_path(&path)?;
      let path = normalize_path::normalize_str(&path);
      if files.insert(path.clone(), source).is_some() {
        return Err(io::Error::new(
          ErrorKind::InvalidInput,
          format!("Duplicate module path {path:?}"),
        ));
      }
    }
    Ok(Self(files))
  }

  fn source(&self, path: &str) -> Option<&String> {
    let source = self.0.get(path);
    #[cfg(windows)]
    let source = source.or_else(|| self.0.get(&path.replace('\\', "/")));
    source
  }
}

impl Vfs for MultiModuleFs {
  fn resolve_module(&self, importer: &str, specifier: &str) -> io::Result<Option<String>> {
    if !is_relative_specifier(specifier) {
      return Ok(None);
    }

    let resolve = |name: &str| {
      resolve_file(importer, name, &relative_path(importer, name), |path| {
        Ok(self.source(path_as_str(path)?).is_some())
      })
    };
    // Prefer explicit virtual IDs. Otherwise a relative URL's search and
    // fragment identify an instance, but are not part of the backing file.
    let path = url_path(specifier);
    // A slash in a query is not a directory. In particular "/../" there
    // must never select a different module during path normalization.
    let raw = if specifier[path.len()..].contains(['/', '\\']) { path } else { specifier };
    resolve(raw)
      .or_else(|error| {
        if error.kind() != ErrorKind::NotFound || (raw == path && !path.contains('%')) {
          return Err(error);
        }
        resolve(&decode_path(path)?)
      })
      .map(Some)
  }

  fn read_file(&self, path: &str) -> io::Result<String> {
    validate_path(path)?;
    self.source(path).cloned().ok_or_else(|| {
      io::Error::new(ErrorKind::NotFound, format!("Module path {path:?} was not found"))
    })
  }

  fn dynamic_import_candidates(&self, _importer: &str, quasis: &[&str]) -> Vec<String> {
    if let Some(first) = quasis.first()
      && !first.is_empty()
      && !is_relative_specifier(first)
    {
      return Vec::new();
    }
    // An unknown interpolation can escape any directory with "../" and
    // turn the entire suffix into a search or fragment with "?" or "#".
    let mut paths: Vec<_> = self
      .0
      .keys()
      .filter(|path| {
        matches!(
          Path::new(path).extension().and_then(|ext| ext.to_str()),
          Some("js" | "mjs" | "cjs")
        )
      })
      .cloned()
      .collect();
    paths.sort_unstable();
    paths
  }
}

fn url_path(specifier: &str) -> &str {
  specifier.split(['?', '#']).next().unwrap()
}

fn decode_path(path: &str) -> io::Result<Cow<'_, str>> {
  if !path.contains('%') {
    return Ok(Cow::Borrowed(path));
  }
  let invalid = || io::Error::new(ErrorKind::NotFound, format!("Invalid module URL path {path:?}"));
  let decoded = percent_encoding::percent_decode_str(path).decode_utf8().map_err(|_| invalid())?;
  // Decoding must not introduce a new path component.
  if decoded.matches(['/', '\\']).count() != path.matches(['/', '\\']).count() {
    return Err(invalid());
  }
  Ok(decoded)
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
  use insta::assert_snapshot;

  #[test]
  fn resolve_filesystem_urls() {
    let mut results = vec![];
    for name in [
      "./array_index.js?next=/../throw_catch.js",
      "./dir/%2e%2e/%74hrow_catch.js#anchor",
      "/tests/fixtures/array_index.js?rev=/",
      "./dir%2F..%2Farray_index.js",
    ] {
      results.push(match StdFs.resolve_module("tests/fixtures/main.js", name) {
        Ok(Some(path)) => path.replace('\\', "/"),
        Ok(None) => "external".to_owned(),
        Err(error) => format!("{:?}", error.kind()),
      });
    }
    assert_snapshot!(results.join("\n"), @"
    tests/fixtures/array_index.js
    tests/fixtures/throw_catch.js
    tests/fixtures/array_index.js
    NotFound
    ");
  }

  #[test]
  fn resolve_virtual_modules() -> io::Result<()> {
    let fs = MultiModuleFs::new(
      ["exact", "exact.js", "dep.js", "dep.mjs", "common.cjs", "dep.js?raw", "sub/dep.js"]
        .map(|file| (format!("./src/{file}"), file.to_string()))
        .into(),
    )?;
    let mut results = vec![];
    for name in [
      "../exact",
      "../sub/../dep",
      "../dep.mjs",
      "../common",
      "../dep.jsx",
      "../dep.js/",
      "pkg",
      "../dep.js?raw",
      "../sub%2Fdep.js",
    ] {
      results.push(match fs.resolve_module("src/app/main.js", name) {
        Ok(Some(path)) => fs.read_file(&path)?,
        Ok(None) => "external".to_owned(),
        Err(error) => format!("{:?}", error.kind()),
      });
    }
    assert_snapshot!(results.join(", "), @"exact, dep.js, dep.mjs, common.cjs, NotFound, IsADirectory, external, dep.js?raw, NotFound");
    Ok(())
  }
}

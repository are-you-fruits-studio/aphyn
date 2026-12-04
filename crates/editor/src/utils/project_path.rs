use std::path::Path;

// '/' separators (on windows '\' is replaced) and no trailing '/' except on roots, so equal paths are equal strings
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ProjectPath(String);

impl ProjectPath {
    pub fn new(path: impl AsRef<Path>) -> Option<Self> {
        path.as_ref().to_str().map(Self::from)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn file_name(&self) -> Option<&str> {
        self.as_path().file_name()?.to_str()
    }

    pub fn parent(&self) -> Option<Self> {
        self.as_path().parent().and_then(Self::new)
    }

    pub fn join(&self, rel: &str) -> Self {
        match self.0.is_empty() || self.0.ends_with('/') {
            true => Self::from(format!("{}{rel}", self.0)),
            false => Self::from(format!("{}/{rel}", self.0)),
        }
    }

    pub fn strip_prefix(&self, base: &Self) -> Option<&str> {
        let rest = self.0.strip_prefix(base.as_str())?;

        match rest.strip_prefix('/') {
            Some(rest) => Some(rest),
            None => (rest.is_empty() || base.0.ends_with('/')).then_some(rest),
        }
    }

    pub fn starts_with(&self, base: &Self) -> bool {
        self.strip_prefix(base).is_some()
    }
}

impl From<String> for ProjectPath {
    fn from(mut path: String) -> Self {
        if cfg!(windows) {
            path = path.replace('\\', "/");
        }

        while path.len() > 1 && path.ends_with('/') && !path.ends_with(":/") {
            path.pop();
        }

        Self(path)
    }
}

impl From<&str> for ProjectPath {
    fn from(path: &str) -> Self {
        Self::from(path.to_string())
    }
}

impl AsRef<Path> for ProjectPath {
    fn as_ref(&self) -> &Path {
        self.as_path()
    }
}

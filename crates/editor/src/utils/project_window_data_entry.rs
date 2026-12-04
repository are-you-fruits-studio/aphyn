use crate::utils::ProjectPath;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectWindowDataEntry {
    pub name: String,
    pub path: ProjectPath,
    pub children: Vec<ProjectWindowDataEntry>,
}

impl ProjectWindowDataEntry {
    pub fn scan(src: &ProjectPath) -> Self {
        Self {
            name: src.file_name().unwrap_or_default().to_string(),
            path: src.clone(),
            children: Self::get_children(src),
        }
    }

    fn from_dir_entry(src: &std::fs::DirEntry) -> Option<Self> {
        let Some(name) = src.file_name().to_str().map(str::to_string) else {
            eprintln!("skipped {:?}. non-utf8 path", src.path());
            return None;
        };

        let path = ProjectPath::new(src.path())?;
        let is_dir = src.file_type().is_ok_and(|t| t.is_dir());

        Some(Self {
            name,
            children: if is_dir { Self::get_children(&path) } else { Vec::new() },
            path,
        })
    }

    fn get_children(src: &ProjectPath) -> Vec<Self> {
        let mut result = Vec::new();

        let Ok(read_dir) = std::fs::read_dir(src) else {
            return result;
        };

        for dir_entry in read_dir {
            if let Ok(dir_entry) = dir_entry
                && let Some(entry) = Self::from_dir_entry(&dir_entry)
            {
                result.push(entry);
            }
        }

        result.sort_by(|l, r| l.name.as_str().cmp(r.name.as_str()));

        result
    }
}

//! Skills a package ships (design §19, step E): the AgentSkills folders
//! (`<name>/SKILL.md`) a pi package's manifest names, given to the agent as
//! yoagent's [`SkillSet`] — a name, a description and where its `SKILL.md`
//! is, in the system prompt; the agent reads the file when a task fits.
//! Nothing of a skill is copied or rewritten: it is read where its package
//! is installed.

#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

use yoagent::SkillSet;

/// The skills taken from the manifest's packages.
#[derive(Debug, Clone, Default)]
pub(crate) struct Taken {
    /// For the agent (`Agent::with_skills`).
    pub set: SkillSet,
    /// Each plugin's, by name, in the manifest's order (none: left out).
    pub by_plugin: Vec<(String, Vec<String>)>,
    /// What was not taken, each "plugin X: …".
    pub notes: Vec<String>,
}

impl Taken {
    /// The folders the agent must be able to read: each skill's own.
    pub(crate) fn folders(&self) -> Vec<PathBuf> {
        self.set
            .skills()
            .iter()
            .map(|s| s.base_dir.clone())
            .collect()
    }

    /// `plugin`'s skills, by name.
    pub(crate) fn of(&self, plugin: &str) -> Vec<String> {
        self.by_plugin
            .iter()
            .find(|(name, _)| name == plugin)
            .map(|(_, skills)| skills.clone())
            .unwrap_or_default()
    }
}

/// Takes each plugin's skills (`found`: a plugin and its `SKILL.md` files,
/// as its package's manifest names them). One that does not read is a note,
/// and so is a name two plugins share (the later plugin's is used).
pub(crate) fn take(found: &[(String, Vec<PathBuf>)]) -> Taken {
    let mut taken = Taken::default();
    for (plugin, files) in found {
        if files.is_empty() {
            continue;
        }
        let (set, notes) = of_plugin(plugin, files);
        taken.notes.extend(notes);
        let names: Vec<String> = set.skills().iter().map(|s| s.name.clone()).collect();
        for name in &names {
            let other = taken
                .by_plugin
                .iter()
                .find(|(_, theirs)| theirs.contains(name));
            if let Some((other, _)) = other {
                taken.notes.push(format!(
                    "plugin {plugin}: its skill `{name}` is named like plugin {other}'s: the agent gets this one"
                ));
            }
        }
        for (_, theirs) in &mut taken.by_plugin {
            theirs.retain(|name| !names.contains(name));
        }
        taken.by_plugin.retain(|(_, theirs)| !theirs.is_empty());
        taken.set.merge(set);
        if !names.is_empty() {
            taken.by_plugin.push((plugin.clone(), names));
        }
    }
    taken
}

/// One plugin's skills. yoagent loads the skill folders of one folder, so
/// the ones the package names are linked into a folder of their own for
/// the moment of loading; a skill's place is its real one.
#[cfg(unix)]
fn of_plugin(plugin: &str, files: &[PathBuf]) -> (SkillSet, Vec<String>) {
    let mut notes = Vec::new();
    let mut note = |why: String| notes.push(format!("plugin {plugin}: {why}"));
    let folder = match tempfile::tempdir() {
        Ok(folder) => folder,
        Err(e) => {
            note(format!("its skills are not loaded: a temp folder: {e}"));
            return (SkillSet::empty(), notes);
        }
    };
    for file in files {
        let Some((dir, name)) = skill_folder(file) else {
            note(format!(
                "its skill {} is not loaded: not a `<name>/SKILL.md`",
                file.display()
            ));
            continue;
        };
        if let Err(e) = std::os::unix::fs::symlink(dir, folder.path().join(name)) {
            note(format!(
                "its skill `{}` is not loaded: {e}",
                name.to_string_lossy()
            ));
        }
    }
    let (set, errors) = SkillSet::load_dir_resilient(folder.path(), &format!("plugin {plugin}"));
    for error in errors {
        // (The path it names is the link's: said by the skill's own.)
        let said = error
            .to_string()
            .replace(&format!("{}/", folder.path().display()), "");
        note(format!("a skill of it is not loaded: {said}"));
    }
    (set, notes)
}

#[cfg(not(unix))]
fn of_plugin(plugin: &str, _files: &[PathBuf]) -> (SkillSet, Vec<String>) {
    let note = format!("plugin {plugin}: its skills are not loaded on this system");
    (SkillSet::empty(), vec![note])
}

/// The folder of a `SKILL.md` and that folder's name.
#[cfg(unix)]
fn skill_folder(file: &Path) -> Option<(&Path, &std::ffi::OsStr)> {
    if file.file_name()? != "SKILL.md" {
        return None;
    }
    let dir = file.parent()?;
    Some((dir, dir.file_name()?))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn skill(root: &Path, name: &str, body: &str) -> PathBuf {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("SKILL.md");
        std::fs::write(&file, body).unwrap();
        file
    }

    fn good(name: &str) -> String {
        format!("---\nname: {name}\ndescription: What {name} does.\n---\nBody.\n")
    }

    #[test]
    fn only_the_named_skills_are_taken_where_they_are() {
        let a = tempfile::tempdir().unwrap();
        let one = skill(a.path(), "one", &good("one"));
        skill(a.path(), "left-out", &good("left-out"));
        let taken = take(&[("a".into(), vec![one.clone()]), ("b".into(), vec![])]);
        assert_eq!(taken.by_plugin, [("a".to_owned(), vec!["one".to_owned()])]);
        assert_eq!(taken.of("a"), ["one"]);
        assert!(taken.of("b").is_empty());
        assert!(taken.notes.is_empty(), "{:?}", taken.notes);
        // Its real place, for the prompt and for the tools that read it.
        let real = std::fs::canonicalize(one.parent().unwrap()).unwrap();
        assert_eq!(taken.folders(), std::slice::from_ref(&real));
        assert_eq!(taken.set.skills()[0].file_path, real.join("SKILL.md"));
        assert!(taken.set.format_for_prompt().contains("<name>one</name>"));
    }

    #[test]
    fn a_skill_that_does_not_read_and_a_shared_name_are_said() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let broken = skill(a.path(), "broken", "no frontmatter\n");
        let same_a = skill(a.path(), "same", &good("same"));
        let same_b = skill(b.path(), "same", &good("same"));
        let odd = a.path().join("README.md");
        let taken = take(&[
            ("a".into(), vec![broken, same_a, odd]),
            ("b".into(), vec![same_b.clone()]),
        ]);
        assert_eq!(taken.by_plugin, [("b".to_owned(), vec!["same".to_owned()])]);
        assert_eq!(taken.set.len(), 1);
        let real = std::fs::canonicalize(same_b.parent().unwrap()).unwrap();
        assert_eq!(taken.folders(), [real]);
        assert_eq!(taken.notes.len(), 3, "{:?}", taken.notes);
        assert!(
            taken.notes[0].starts_with("plugin a: its skill ")
                && taken.notes[0].ends_with("is not loaded: not a `<name>/SKILL.md`")
        );
        assert!(
            taken.notes[1].starts_with("plugin a: a skill of it is not loaded: SKILL.md in broken/SKILL.md has invalid frontmatter"),
            "{:?}",
            taken.notes
        );
        assert_eq!(
            taken.notes[2],
            "plugin b: its skill `same` is named like plugin a's: the agent gets this one"
        );
    }
}

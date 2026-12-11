use crate::{editor::Editor, term};
use axio_core::crypto::{base64url, random};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::Command;

#[cold]
pub fn edit_prompt(editor: &mut Editor, raw: &term::RawMode, row: usize) -> Result<(), String> {
    print!("\r");
    if row > 0 {
        print!("\x1b[{row}A");
    }
    print!("\x1b[J");
    let _ = io::stdout().flush();
    let edited = match Draft::new(&editor.text()) {
        Ok(mut draft) => raw.with_cooked(|| draft.edit())?,
        Err(e) => Err(e),
    };
    match edited {
        Ok(text) => editor.prefill(&text),
        Err(e) => eprintln!("axio: editor: {}", term::clean(&e.to_string())),
    }
    Ok(())
}

struct Draft {
    path: PathBuf,
    command: Command,
}

impl Draft {
    fn new(text: &str) -> io::Result<Self> {
        let visual = std::env::var("VISUAL").ok();
        let editor = std::env::var("EDITOR").ok();
        let mut command = editor_command(visual.as_deref(), editor.as_deref())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
        let name = base64url(&random(12).map_err(io::Error::other)?);
        let path = std::env::temp_dir().join(format!("axio-draft-{name}.md"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        command.arg(&path);
        let mut file = options.open(&path)?;
        let draft = Self { path, command };
        let written = file.write_all(text.as_bytes());
        drop(file);
        written?;
        Ok(draft)
    }

    fn edit(&mut self) -> io::Result<String> {
        let status = term::editor_status(&mut self.command)?;
        if !status.success() {
            return Err(io::Error::other("editor exited unsuccessfully"));
        }
        let text = fs::read_to_string(&self.path)?;
        Ok(term::clean(text.trim_start_matches('\u{feff}')))
    }
}

impl Drop for Draft {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn editor_command(visual: Option<&str>, editor: Option<&str>) -> Result<Command, &'static str> {
    let default = if cfg!(windows) { "notepad" } else { "vi" };
    let command = visual
        .filter(|s| !s.trim().is_empty())
        .or(editor.filter(|s| !s.trim().is_empty()))
        .unwrap_or(default);
    let mut words = words(command)?.into_iter();
    let program = words
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("editor command has no program")?;
    #[cfg(windows)]
    let program = {
        // Rust can implicitly run cmd.exe for a batch file.
        match std::path::Path::new(&program).extension() {
            None => program + ".exe",
            Some(ext) if ext.eq_ignore_ascii_case("exe") || ext.eq_ignore_ascii_case("com") => {
                program
            }
            _ => {
                return Err("editor command must name an executable (.exe or .com)");
            }
        }
    };
    let mut command = Command::new(program);
    command.args(words);
    Ok(command)
}

/// Shell quoting and escaping, without expanding variables or metacharacters.
fn words(command: &str) -> Result<Vec<String>, &'static str> {
    let mut args = Vec::new();
    let mut chars = command.chars().peekable();
    let mut quote = None;
    let mut word = String::new();
    let mut started = false;
    while let Some(ch) = chars.next() {
        match ch {
            ch if quote == Some(ch) => quote = None,
            '\'' | '"' if quote.is_none() => {
                quote = Some(ch);
                started = true;
            }
            ch if ch.is_ascii_whitespace() && quote.is_none() => {
                if started {
                    args.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            '\\' if quote != Some('\'') => {
                match (quote, chars.peek().copied()) {
                    (_, Some('\n')) => {
                        chars.next();
                        continue;
                    }
                    (Some('"'), Some('"' | '$' | '`')) => {}
                    (Some('"'), Some('\\')) if !cfg!(windows) => {}
                    (None, Some(c))
                        if !cfg!(windows) || c.is_ascii_whitespace() || matches!(c, '"' | '\'') => {
                    }
                    (None, None) if !cfg!(windows) => {
                        return Err("unterminated escape in editor command");
                    }
                    _ => {
                        started = true;
                        word.push(ch);
                        continue;
                    }
                }
                started = true;
                word.extend(chars.next());
            }
            _ => {
                started = true;
                word.push(ch);
            }
        }
    }
    if quote.is_some() {
        return Err("unterminated quote in editor command");
    }
    if started {
        args.push(word);
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_precedence_and_quoted_arguments() {
        let cmd =
            editor_command(Some(r#"code --wait 'two words' "" $(literal)"#), Some("vi")).unwrap();
        assert_eq!(
            cmd.get_program(),
            if cfg!(windows) { "code.exe" } else { "code" }
        );
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["--wait", "two words", "", "$(literal)"]
        );
        assert_eq!(
            editor_command(Some(" "), Some("vim"))
                .unwrap()
                .get_program(),
            if cfg!(windows) { "vim.exe" } else { "vim" }
        );
        assert_eq!(
            editor_command(None, None).unwrap().get_program(),
            if cfg!(windows) { "notepad.exe" } else { "vi" }
        );
        assert!(editor_command(Some("vi 'bad"), None).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn windows_editor_preserves_path_separators_and_rejects_batch_files() {
        let program = r"\\server\path with spaces\editor.exe";
        let cmd = editor_command(Some(&format!(r#""{program}" --wait"#)), None).unwrap();
        assert_eq!(cmd.get_program(), program);
        assert!(editor_command(Some("editor.CMD"), None).is_err());
    }
}

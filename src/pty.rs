//! PTY spawning, shell integration (OSC 133), and background reader thread.

use crate::grid::Grid;
use crate::{Ev, config, debug_log, graphics, record, update};
use nix::libc;
use nix::pty::{ForkptyResult, Winsize, forkpty};
use std::ffi::CString;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{FromRawFd, IntoRawFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use vte::Parser;
use winit::event_loop::EventLoopProxy;

pub struct Term {
    pub grid: Grid,
    pub parser: Parser,
    /// Cmd+Shift+R: this pane's output is being saved as an asciinema cast.
    pub recorder: Option<record::Recorder>,
    /// Takes image commands (APC) out of the output before the VT parser, which drops them.
    pub apc: graphics::ApcSplit,
}

/// Makes zsh report prompt and command boundaries (OSC 133) so the terminal can draw command
/// blocks. The temporary ZDOTDIR only holds a .zshenv that restores the user's own ZDOTDIR and
/// sources their .zshenv before adding the hooks.
const ZSH_INTEGRATION: &str = r#"# litty shell integration (OSC 133 prompt marks).
if [[ -n "$LT_ORIG_ZDOTDIR" ]]; then ZDOTDIR="$LT_ORIG_ZDOTDIR"; else unset ZDOTDIR; fi
unset LT_ORIG_ZDOTDIR
[[ -f "${ZDOTDIR:-$HOME}/.zshenv" ]] && source "${ZDOTDIR:-$HOME}/.zshenv"
if [[ -o interactive ]]; then
  __lt_precmd() { printf '\e]133;D;%s\a\e]133;A\a\e]7;file://%s%s\a' "$?" "$HOST" "${PWD// /%20}"; }
  __lt_preexec() {
    # The command line, URL-encoded, so the terminal can name it when it finishes.
    local LC_ALL=C s=${1[1,200]} o= c i
    for (( i = 1; i <= $#s; i++ )); do
      c=$s[i]
      if [[ $c == [A-Za-z0-9._~/-] ]]; then o+=$c; else printf -v c '%%%02X' "'$c"; o+=$c; fi
    done
    printf '\e]133;C;cmdline_url=%s\a' "$o"
  }
  autoload -Uz add-zsh-hook
  add-zsh-hook precmd __lt_precmd
  add-zsh-hook preexec __lt_preexec
fi
"#;

/// The same for bash. litty starts it as `-bash --posix` with ENV pointing here: a POSIX-mode shell
/// reads only $ENV, so this script leaves POSIX mode and reads the usual login files itself before
/// adding the hooks. The command line comes from history in PS0 (bash 4.4+), and only when this
/// line was saved (so HISTCONTROL=ignorespace never names the wrong command).
const BASH_INTEGRATION: &str = r#"# litty shell integration (OSC 133 prompt marks).
builtin set +o posix
if [ -n "${LT_ORIG_ENV+x}" ]; then export ENV="$LT_ORIG_ENV"; else builtin unset ENV; fi
builtin unset LT_ORIG_ENV
[ -r /etc/profile ] && builtin source /etc/profile
for __lt_f in ~/.bash_profile ~/.bash_login ~/.profile; do
  [ -r "$__lt_f" ] && { builtin source "$__lt_f"; break; }
done
builtin unset __lt_f
__lt_precmd() {
  local s=$?
  __lt_next=$HISTCMD
  builtin printf '\e]133;D;%s\a\e]133;A\a\e]7;file://%s%s\a' "$s" "$HOSTNAME" "${PWD// /%20}"
  return $s
}
__lt_preexec() {
  local LC_ALL=C h s o= c i
  h=$(HISTTIMEFORMAT= builtin history 1)
  h=${h#"${h%%[![:space:]]*}"}
  if [ "${h%%[![:digit:]]*}" = "$__lt_next" ]; then
    s=${h#*[[:digit:]]  }
    s=${s:0:200}
    for (( i = 0; i < ${#s}; i++ )); do
      c=${s:i:1}
      case $c in [A-Za-z0-9._~/-]) o+=$c ;; *) builtin printf -v c '%%%02X' "'$c"; o+=$c ;; esac
    done
  fi
  builtin printf '\e]133;C;cmdline_url=%s\a' "$o"
}
PROMPT_COMMAND="__lt_precmd${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
PS0='$(__lt_preexec)'"${PS0:-}"
"#;

/// The same for fish, found through XDG_DATA_DIRS as a vendor configuration snippet.
const FISH_INTEGRATION: &str = r#"# litty shell integration (OSC 133 prompt marks).
if set -q LT_ORIG_XDG_DATA_DIRS
    if test -n "$LT_ORIG_XDG_DATA_DIRS"
        set -gx XDG_DATA_DIRS $LT_ORIG_XDG_DATA_DIRS
    else
        set -e XDG_DATA_DIRS
    end
    set -e LT_ORIG_XDG_DATA_DIRS
end
if status is-interactive
    function __lt_prompt --on-event fish_prompt
        printf '\e]133;D;%s\a\e]133;A\a\e]7;file://%s%s\a' "$__lt_status" $hostname (string replace -a ' ' '%20' -- $PWD)
    end
    function __lt_preexec --on-event fish_preexec
        printf '\e]133;C;cmdline_url=%s\a' (string escape --style=url -- (string sub -l 200 -- $argv[1]))
    end
    function __lt_postexec --on-event fish_postexec
        set -g __lt_status $status
    end
end
"#;

/// Write a shell integration script to `<cache>/litty/<dir>/<file>`; returns that directory.
fn install_integration(dir: &str, file: &str, script: &str) -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    let dir = cache.join("litty").join(dir);
    let path = dir.join(file);
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(path, script).ok()?;
    Some(dir)
}

/// Look `name` up in PATH (the child is started with execve, which does no lookup itself).
fn resolve_program(name: &str) -> Option<CString> {
    let path = if name.contains('/') {
        PathBuf::from(name)
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())?
    };
    CString::new(path.to_str()?).ok()
}

/// Start `command` (`litty -e cmd args...`), or a login shell if empty, on a new PTY, in
/// `cwd` if given. Returns the PTY master and the child's pid.
///
/// Everything the child needs is built before forking: other threads exist by now, so the child
/// may only call async-signal-safe functions (chdir, execve, _exit) and the environment is
/// passed explicitly instead of mutating our own.
pub fn spawn_shell(size: &Winsize, command: &[String], cwd: Option<&str>) -> Option<(File, i32)> {
    let login = command.is_empty();
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let name = shell.rsplit('/').next().unwrap_or("sh");
    let (path, mut argv): (CString, Vec<CString>) = if login {
        // Login shell, like other terminals: argv[0] is "-name".
        (CString::new(shell.clone()).ok()?, vec![CString::new(format!("-{name}")).ok()?])
    } else {
        (resolve_program(&command[0])?, command.iter().map(|a| CString::new(a.as_str()).ok()).collect::<Option<_>>()?)
    };

    let mut env: Vec<(String, String)> =
        std::env::vars_os().map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned())).collect();
    let mut set = |k: &str, v: String| {
        env.retain(|(ek, _)| ek != k);
        env.push((k.to_string(), v));
    };
    set("TERM", config::get().term.clone().unwrap_or_else(|| "xterm-256color".into()));
    set("COLORTERM", "truecolor".into());
    set("TERM_PROGRAM", "litty".into());
    set("TERM_PROGRAM_VERSION", update::VERSION.into());
    // The app bundle carries litty's terminfo (xterm-litty); the trailing ':' keeps the system's.
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.join("Resources/terminfo"))).filter(|d| d.is_dir()) {
        let rest = std::env::var("TERMINFO_DIRS").unwrap_or_default();
        set("TERMINFO_DIRS", format!("{}:{rest}", dir.display()));
    }
    if std::env::var_os("LANG").is_none() {
        set("LANG", "en_US.UTF-8".into());
    }
    // Shell integration: the shell reports prompts and commands (OSC 133) for command blocks.
    match name {
        "zsh" if login => {
            if let Some(dir) = install_integration("zsh", ".zshenv", ZSH_INTEGRATION) {
                set("LT_ORIG_ZDOTDIR", std::env::var("ZDOTDIR").unwrap_or_default());
                set("ZDOTDIR", dir.to_string_lossy().into_owned());
            }
        }
        "bash" if login => {
            if let Some(dir) = install_integration("bash", "litty.bash", BASH_INTEGRATION) {
                if let Ok(env) = std::env::var("ENV") {
                    set("LT_ORIG_ENV", env);
                }
                set("ENV", dir.join("litty.bash").to_string_lossy().into_owned());
                argv.push(CString::new("--posix").ok()?);
            }
        }
        "fish" if login => {
            if let Some(dir) = install_integration("fish", "fish/vendor_conf.d/litty.fish", FISH_INTEGRATION) {
                let orig = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
                let rest = if orig.is_empty() { "/usr/local/share:/usr/share" } else { &orig };
                set("XDG_DATA_DIRS", format!("{}:{rest}", dir.display()));
                set("LT_ORIG_XDG_DATA_DIRS", orig);
            }
        }
        _ => {}
    }
    let envp: Vec<CString> = env.iter().filter_map(|(k, v)| CString::new(format!("{k}={v}")).ok()).collect();
    let cwd = cwd.and_then(|c| CString::new(c).ok());

    // SAFETY: the child only chdirs and execs (or exits), using data prepared above.
    match unsafe { forkpty(Some(size), None).ok()? } {
        ForkptyResult::Parent { master, child } => Some((unsafe { File::from_raw_fd(master.into_raw_fd()) }, child.as_raw())),
        ForkptyResult::Child => unsafe {
            if let Some(dir) = &cwd {
                libc::chdir(dir.as_ptr());
            }
            let _ = nix::unistd::execve(&path, &argv, &envp);
            libc::_exit(127)
        },
    }
}

/// Size of each locked parse slice. A 64 KiB read is parsed in 4 KiB chunks so the UI thread can
/// interleave input, redraws and wakes even while a command floods the PTY.
const PARSE_CHUNK: usize = 4096;

/// Parse `bytes` into the grid in bounded slices, releasing the terminal lock between chunks.
fn feed_output(term: &Mutex<Term>, bytes: &[u8], reply: &mut Vec<u8>) {
    for chunk in bytes.chunks(PARSE_CHUNK) {
        // Recover a poisoned lock instead of silently stopping this pane's PTY reader.
        let mut t = crate::lock(term);
        let Term { grid, parser, recorder, apc } = &mut *t;
        apc.split(chunk, |piece| match piece {
            graphics::Piece::Text(text) => parser.advance(grid, text),
            graphics::Piece::Apc(payload) => grid.apc(payload),
        });
        if let Some(r) = recorder {
            r.output(chunk);
        }
        let r = std::mem::take(&mut grid.reply);
        reply.extend_from_slice(&r);
    }
}

/// Reader thread: parses PTY output straight into the grid (the lock gives backpressure), then
/// reaps the child and reports the exit.
pub fn spawn_reader(id: usize, mut pty: File, term: Arc<Mutex<Term>>, pending: Arc<AtomicBool>, exited: Arc<AtomicBool>, pid: i32, proxy: EventLoopProxy<Ev>) {
    std::thread::spawn(move || {
        let mut buf = vec![0u8; 1 << 16];
        let mut reply = Vec::new();
        loop {
            let n = match pty.read(&mut buf) {
                Ok(n) if n > 0 => n,
                _ => break,
            };
            debug_log("out", &buf[..n]);
            reply.clear();
            feed_output(&term, &buf[..n], &mut reply);
            if !reply.is_empty() {
                let _ = pty.write_all(&reply);
            }
            if !pending.swap(true, Ordering::SeqCst) && proxy.send_event(Ev::Wake(id)).is_err() {
                return;
            }
        }
        // SAFETY: reaps our own child; the flag stops anyone signalling a recycled pid afterwards.
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        exited.store(true, Ordering::SeqCst);
        let _ = proxy.send_event(Ev::Exit(id));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(command: &[&str], cwd: Option<&str>) -> String {
        let size = Winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
        let command: Vec<String> = command.iter().map(|s| s.to_string()).collect();
        let (mut master, pid) = spawn_shell(&size, &command, cwd).expect("spawn");
        let mut out = String::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = master.read(&mut buf) {
            if n == 0 {
                break;
            }
            out.push_str(&String::from_utf8_lossy(&buf[..n]));
        }
        unsafe { libc::waitpid(pid, std::ptr::null_mut(), 0) };
        out
    }

    #[test]
    fn spawns_in_cwd_with_terminal_environment() {
        // Run from a multi-threaded test harness on purpose: tabs are opened after threads exist.
        let out = run(&["sh", "-c", "pwd -P; echo $TERM $COLORTERM"], Some("/tmp"));
        assert!(out.contains("tmp"), "{out:?}");
        assert!(out.contains("xterm-256color truecolor"), "{out:?}");
    }

    #[test]
    fn chunked_parse_preserves_sequences_across_lock_releases() {
        let mut grid = Grid::new(40, 6);
        grid.cell_px = (10, 20);
        let term = Mutex::new(Term { grid, parser: Parser::new(), recorder: None, apc: Default::default() });
        // Put an OSC title right across a PARSE_CHUNK boundary.
        let mut bytes = vec![b'a'; PARSE_CHUNK - 1];
        bytes.extend_from_slice(b"\x1b]0;chunked title\x07");
        bytes.extend_from_slice(b"\x1b]7;file://host/tmp\x07");
        let mut reply = Vec::new();
        feed_output(&term, &bytes, &mut reply);
        let t = crate::lock(&term);
        assert_eq!(t.grid.tab_title, "chunked title");
        assert_eq!(t.grid.cwd.as_deref(), Some("/tmp"));
    }

    #[test]
    fn missing_program_fails_cleanly() {
        let size = Winsize { ws_row: 24, ws_col: 80, ws_xpixel: 0, ws_ypixel: 0 };
        assert!(spawn_shell(&size, &["definitely-not-a-program-xyz".to_string()], None).is_none());
    }
}

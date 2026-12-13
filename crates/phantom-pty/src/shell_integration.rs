#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::path::PathBuf;

/// Prepares lightweight OSC 133 + OSC 7 shell integration environment variables.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn prepare_shell_env(shell_path: &str) -> Vec<(String, String)> {
    let base_dir = std::env::temp_dir().join("phantom-shell-integration");
    if std::fs::create_dir_all(&base_dir).is_err() {
        return Vec::new();
    }

    let shell_name = std::path::Path::new(shell_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let mut env = Vec::new();
    if shell_name.contains("zsh") {
        let zdotdir = base_dir.join("zsh");
        if std::fs::create_dir_all(&zdotdir).is_ok() {
            let orig_zdotdir = std::env::var("ZDOTDIR")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".into());
            let _ = std::fs::write(zdotdir.join(".zshenv"), zsh_zshenv());
            let _ = std::fs::write(zdotdir.join(".zprofile"), zsh_zprofile());
            let _ = std::fs::write(zdotdir.join(".zshrc"), zsh_zshrc());
            env.push(("PHANTOM_ORIG_ZDOTDIR".into(), orig_zdotdir));
            env.push(("ZDOTDIR".into(), zdotdir.to_string_lossy().into_owned()));
        }
    } else if shell_name.contains("bash") {
        let bash_hook = base_dir.join("phantom.bash");
        if std::fs::write(&bash_hook, bash_rc()).is_ok() {
            env.push((
                "PHANTOM_BASH_HOOK".into(),
                bash_hook.to_string_lossy().into_owned(),
            ));
        }
    }
    env.push(("TERM_PROGRAM".into(), "phantom".into()));
    env.push(("COLORTERM".into(), "truecolor".into()));
    env
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zshenv() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" && -f "$PHANTOM_ORIG_ZDOTDIR/.zshenv" ]]; then
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR" source "$PHANTOM_ORIG_ZDOTDIR/.zshenv"
fi
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zprofile() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" && -f "$PHANTOM_ORIG_ZDOTDIR/.zprofile" ]]; then
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR" source "$PHANTOM_ORIG_ZDOTDIR/.zprofile"
fi
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zshrc() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" ]]; then
  local _phantom_saved="$ZDOTDIR"
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR"
  [[ -f "$ZDOTDIR/.zshrc" ]] && source "$ZDOTDIR/.zshrc"
fi
__phantom_in_cmd=0
__phantom_preexec() {
  __phantom_in_cmd=1
  printf '\e]133;C\a'
}
__phantom_precmd() {
  local _ec=$?
  if (( __phantom_in_cmd )); then
    printf '\e]133;D;%d\a' "$_ec"
    __phantom_in_cmd=0
  fi
  printf '\e]7;file://%s%s\a' "${HOST:-localhost}" "$PWD"
  printf '\e]133;A\a'
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd __phantom_precmd
add-zsh-hook preexec __phantom_preexec
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn bash_rc() -> &'static str {
    r#"[[ -f "$HOME/.bashrc" ]] && source "$HOME/.bashrc"
__phantom_prompt() {
  local ec=$?
  printf '\e]133;D;%d\a\e]7;file://%s%s\a\e]133;A\a' "$ec" "$HOSTNAME" "$PWD"
}
PROMPT_COMMAND="__phantom_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn integration_dir() -> PathBuf {
    std::env::temp_dir().join("phantom-shell-integration")
}

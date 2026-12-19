#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::path::{Path, PathBuf};
#[cfg(not(any(target_os = "ios", target_os = "android")))]
use std::sync::atomic::{AtomicU64, Ordering};

/// Parsed Ghostty-compatible `shell-integration-features` flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellIntegrationFeatures {
    pub cursor: bool,
    pub sudo: bool,
    pub title: bool,
    pub path: bool,
    pub ssh_env: bool,
    pub ssh_terminfo: bool,
}

impl Default for ShellIntegrationFeatures {
    /// Matches Ghostty 1.4.0 default: `cursor,no-sudo,title,no-ssh-env,no-ssh-terminfo,path`.
    fn default() -> Self {
        Self {
            cursor: true,
            sudo: false,
            title: true,
            path: true,
            ssh_env: false,
            ssh_terminfo: false,
        }
    }
}

impl ShellIntegrationFeatures {
    pub fn parse(spec: Option<&str>) -> Self {
        let Some(raw) = spec.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::default();
        };
        if raw.eq_ignore_ascii_case("true") {
            return Self {
                cursor: true,
                sudo: true,
                title: true,
                path: true,
                ssh_env: true,
                ssh_terminfo: true,
            };
        }
        if raw.eq_ignore_ascii_case("false") || raw.eq_ignore_ascii_case("none") {
            return Self {
                cursor: false,
                sudo: false,
                title: false,
                path: false,
                ssh_env: false,
                ssh_terminfo: false,
            };
        }
        let mut features = Self::default();
        for token in raw.split(',') {
            match token.trim() {
                "cursor" => features.cursor = true,
                "no-cursor" => features.cursor = false,
                "sudo" => features.sudo = true,
                "no-sudo" => features.sudo = false,
                "title" => features.title = true,
                "no-title" => features.title = false,
                "path" => features.path = true,
                "no-path" => features.path = false,
                "ssh-env" => features.ssh_env = true,
                "no-ssh-env" => features.ssh_env = false,
                "ssh-terminfo" => features.ssh_terminfo = true,
                "no-ssh-terminfo" => features.ssh_terminfo = false,
                _ => {}
            }
        }
        features
    }

    pub fn to_feature_string(self) -> String {
        let flag = |on: bool, name: &str| {
            if on {
                name.to_owned()
            } else {
                format!("no-{name}")
            }
        };
        [
            flag(self.cursor, "cursor"),
            flag(self.sudo, "sudo"),
            flag(self.title, "title"),
            flag(self.path, "path"),
            flag(self.ssh_env, "ssh-env"),
            flag(self.ssh_terminfo, "ssh-terminfo"),
        ]
        .join(",")
    }
}

/// Environment variables and optional startup arguments for automatic shell integration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellIntegrationLaunch {
    pub env: Vec<(String, String)>,
    pub extra_args: Vec<String>,
    /// True when the shell integration wrapper handles login profile sourcing itself
    /// (e.g. bash `--rcfile`, which GNU bash ignores if `-l` is also passed).
    pub replaces_login_flag: bool,
}

/// Prepares lightweight OSC 133 + OSC 7 shell integration environment variables.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn prepare_shell_env(shell_path: &str) -> Vec<(String, String)> {
    prepare_shell_launch(shell_path, None, cfg!(target_os = "macos")).env
}

/// Prepares shell integration environment variables and startup args respecting feature flags.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn prepare_shell_launch(
    shell_path: &str,
    features_spec: Option<&str>,
    login_shell: bool,
) -> ShellIntegrationLaunch {
    let base_dir = integration_dir();
    if std::fs::create_dir_all(&base_dir).is_err() {
        return ShellIntegrationLaunch::default();
    }

    let features = ShellIntegrationFeatures::parse(features_spec);
    let shell_name = Path::new(shell_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut launch = ShellIntegrationLaunch::default();
    launch.env.push((
        "PHANTOM_SHELL_FEATURES".into(),
        features.to_feature_string(),
    ));

    if shell_name.contains("zsh") {
        let zdotdir = base_dir.join("zsh");
        if std::fs::create_dir_all(&zdotdir).is_ok() {
            let orig_zdotdir = std::env::var("ZDOTDIR")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".into());
            let _ = write_file_atomic(&zdotdir.join(".zshenv"), zsh_zshenv());
            let _ = write_file_atomic(&zdotdir.join(".zprofile"), zsh_zprofile());
            let _ = write_file_atomic(&zdotdir.join(".zshrc"), zsh_zshrc());
            let _ = write_file_atomic(&zdotdir.join(".zlogin"), zsh_zlogin());
            launch.env.push(("PHANTOM_ORIG_ZDOTDIR".into(), orig_zdotdir));
            launch
                .env
                .push(("ZDOTDIR".into(), zdotdir.to_string_lossy().into_owned()));
        }
    } else if shell_name.contains("bash") {
        let bash_dir = base_dir.join("bash");
        let bash_hook = bash_dir.join("phantom.bash");
        if std::fs::create_dir_all(&bash_dir).is_ok()
            && write_file_atomic(&bash_hook, bash_rc()).is_ok()
        {
            let hook_str = bash_hook.to_string_lossy().into_owned();
            launch.env.push(("PHANTOM_BASH_HOOK".into(), hook_str.clone()));
            launch.env.push((
                "PHANTOM_BASH_LOGIN".into(),
                if login_shell { "1" } else { "0" }.into(),
            ));
            // `--rcfile` is ignored by GNU bash when `-l` is set, so phantom.bash sources login profiles.
            launch.extra_args.push("--rcfile".into());
            launch.extra_args.push(hook_str);
            launch.replaces_login_flag = true;
        }
    } else if shell_name.contains("fish") {
        let fish_conf_dir = base_dir.join("fish").join("vendor_conf.d");
        let fish_hook = fish_conf_dir.join("phantom-shell-integration.fish");
        if std::fs::create_dir_all(&fish_conf_dir).is_ok()
            && write_file_atomic(&fish_hook, fish_integration()).is_ok()
        {
            launch
                .env
                .push(("XDG_DATA_DIRS".into(), prepend_xdg_data_dir(&base_dir)));
        }
    } else if shell_name.contains("elvish") {
        let elvish_lib_dir = base_dir.join("elvish").join("lib");
        let elvish_hook = elvish_lib_dir.join("phantom-shell-integration.elv");
        if std::fs::create_dir_all(&elvish_lib_dir).is_ok()
            && write_file_atomic(&elvish_hook, elvish_integration()).is_ok()
        {
            launch
                .env
                .push(("XDG_DATA_DIRS".into(), prepend_xdg_data_dir(&base_dir)));
        }
    }

    launch.env.push(("TERM_PROGRAM".into(), "phantom".into()));
    launch.env.push(("COLORTERM".into(), "truecolor".into()));
    launch
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn prepend_xdg_data_dir(base_dir: &Path) -> String {
    let base = base_dir.to_string_lossy();
    match std::env::var("XDG_DATA_DIRS") {
        Ok(existing) if !existing.is_empty() => {
            if existing.split(':').any(|p| p == base.as_ref()) {
                existing
            } else {
                format!("{base}:{existing}")
            }
        }
        _ => format!("{base}:/usr/local/share:/usr/share"),
    }
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn write_file_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    if let Ok(existing) = std::fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("tmp.{}.{seq}", std::process::id()));
    std::fs::write(&tmp, content)?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zshenv() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" && -f "$PHANTOM_ORIG_ZDOTDIR/.zshenv" ]]; then
  _phantom_saved_zdotdir="$ZDOTDIR"
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR"
  source "$PHANTOM_ORIG_ZDOTDIR/.zshenv"
  ZDOTDIR="$_phantom_saved_zdotdir"
  unset _phantom_saved_zdotdir
fi
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zprofile() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" && -f "$PHANTOM_ORIG_ZDOTDIR/.zprofile" ]]; then
  _phantom_saved_zdotdir="$ZDOTDIR"
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR"
  source "$PHANTOM_ORIG_ZDOTDIR/.zprofile"
  ZDOTDIR="$_phantom_saved_zdotdir"
  unset _phantom_saved_zdotdir
fi
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zlogin() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" ]]; then
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR"
  [[ -f "$PHANTOM_ORIG_ZDOTDIR/.zlogin" ]] && source "$PHANTOM_ORIG_ZDOTDIR/.zlogin"
fi
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_zshrc() -> &'static str {
    r#"if [[ -n "${PHANTOM_ORIG_ZDOTDIR:-}" ]]; then
  ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR"
  [[ -f "$PHANTOM_ORIG_ZDOTDIR/.zshrc" ]] && source "$PHANTOM_ORIG_ZDOTDIR/.zshrc"
fi

__phantom_has_feature() {
  case ",${PHANTOM_SHELL_FEATURES:-cursor,title,path}," in
    *",no-$1,"*) return 1 ;;
    *",$1,"*) return 0 ;;
    *) return 1 ;;
  esac
}

__phantom_in_cmd=0
__phantom_preexec() {
  emulate -L zsh
  __phantom_in_cmd=1
  if __phantom_has_feature cursor; then
    printf '\e[0 q'
  fi
  if __phantom_has_feature title; then
    local _cmd="${1%%$'\n'*}"
    printf '\e]2;%s\a' "${_cmd:0:120}"
  fi
  printf '\e]133;C\a'
}

__phantom_precmd() {
  local _ec=$?
  emulate -L zsh
  if (( __phantom_in_cmd )); then
    printf '\e]133;D;%d\a' "$_ec"
    __phantom_in_cmd=0
  fi
  if __phantom_has_feature path; then
    printf '\e]7;file://%s%s\a' "${HOST:-localhost}" "$PWD"
  fi
  if __phantom_has_feature title; then
    printf '\e]2;%s\a' "${PWD/#$HOME/~}"
  fi
  if __phantom_has_feature cursor; then
    printf '\e[5 q'
  fi
  printf '\e]133;A\a'
  local _b_mark=$'%{\e]133;B\a%}'
  if [[ "$PS1" != *"$_b_mark"* ]]; then
    PS1="${PS1}${_b_mark}"
  fi
}

if __phantom_has_feature sudo; then
  sudo() {
    TERM="${TERM:-xterm-256color}" command sudo "$@"
  }
fi

autoload -Uz add-zsh-hook
add-zsh-hook precmd __phantom_precmd
add-zsh-hook preexec __phantom_preexec
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn bash_rc() -> &'static str {
    r#"if [[ "${PHANTOM_BASH_LOGIN:-0}" == "1" ]]; then
  [[ -r /etc/profile ]] && source /etc/profile
  if [[ -r "$HOME/.bash_profile" ]]; then
    source "$HOME/.bash_profile"
  elif [[ -r "$HOME/.bash_login" ]]; then
    source "$HOME/.bash_login"
  elif [[ -r "$HOME/.profile" ]]; then
    source "$HOME/.profile"
  elif [[ -r "$HOME/.bashrc" ]]; then
    source "$HOME/.bashrc"
  fi
else
  [[ -r "$HOME/.bashrc" ]] && source "$HOME/.bashrc"
fi

__phantom_has_feature() {
  case ",${PHANTOM_SHELL_FEATURES:-cursor,title,path}," in
    *",no-$1,"*) return 1 ;;
    *",$1,"*) return 0 ;;
    *) return 1 ;;
  esac
}

__phantom_in_cmd=0
__phantom_ready=0

__phantom_precmd() {
  local _ec=$?
  __phantom_ready=0
  if (( __phantom_in_cmd )); then
    printf '\e]133;D;%d\a' "$_ec"
    __phantom_in_cmd=0
  fi
  if __phantom_has_feature path; then
    printf '\e]7;file://%s%s\a' "${HOSTNAME:-localhost}" "$PWD"
  fi
  if __phantom_has_feature title; then
    printf '\e]2;%s\a' "${PWD/#$HOME/~}"
  fi
  if __phantom_has_feature cursor; then
    printf '\e[5 q'
  fi
  printf '\e]133;A\a'
  local _b_mark='\[\e]133;B\a\]'
  case "$PS1" in
    *"$_b_mark"*) ;;
    *) PS1="${PS1}${_b_mark}" ;;
  esac
  return "$_ec"
}

__phantom_postcmd() {
  __phantom_ready=1
}

__phantom_preexec() {
  [[ -n "${COMP_LINE:-}" ]] && return
  (( __phantom_ready )) || return
  case "$BASH_COMMAND" in
    __phantom_*|"$PROMPT_COMMAND") return ;;
  esac
  __phantom_ready=0
  __phantom_in_cmd=1
  if __phantom_has_feature cursor; then
    printf '\e[0 q'
  fi
  if __phantom_has_feature title; then
    printf '\e]2;%s\a' "${BASH_COMMAND:0:120}"
  fi
  printf '\e]133;C\a'
}

if __phantom_has_feature sudo; then
  sudo() {
    TERM="${TERM:-xterm-256color}" command sudo "$@"
  }
fi

if [[ -n "${PROMPT_COMMAND:-}" ]]; then
  if declare -p PROMPT_COMMAND 2>/dev/null | grep -q '^declare -a'; then
    PROMPT_COMMAND=("__phantom_precmd" "${PROMPT_COMMAND[@]}" "__phantom_postcmd")
  else
    PROMPT_COMMAND="__phantom_precmd;${PROMPT_COMMAND};__phantom_postcmd"
  fi
else
  PROMPT_COMMAND="__phantom_precmd;__phantom_postcmd"
fi
trap '__phantom_preexec' DEBUG
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn fish_integration() -> &'static str {
    r#"if not status is-interactive
    exit
end

function __phantom_has_feature
    set -l feats ",$PHANTOM_SHELL_FEATURES,"
    if test "$feats" = ",,"
        set feats ",cursor,title,path,"
    end
    if string match -q "*,no-$argv[1],*" -- "$feats"
        return 1
    end
    string match -q "*,$argv[1],*" -- "$feats"
end

function __phantom_report_pwd --on-variable PWD
    if __phantom_has_feature path
        printf '\e]7;file://%s%s\a' (hostname) "$PWD"
    end
end

function __phantom_preexec --on-event fish_preexec
    set -g __phantom_in_cmd 1
    if __phantom_has_feature cursor
        printf '\e[0 q'
    end
    if __phantom_has_feature title
        printf '\e]2;%s\a' (string sub -l 120 -- "$argv[1]")
    end
    printf '\e]133;C\a'
end

function __phantom_postexec --on-event fish_postexec
    set -l _ec $status
    if test "$__phantom_in_cmd" = "1"
        printf '\e]133;D;%d\a' $_ec
        set -g __phantom_in_cmd 0
    end
end

function __phantom_restore_status
    return $argv[1]
end

if functions -q fish_prompt; and not functions -q __phantom_orig_fish_prompt
    functions -c fish_prompt __phantom_orig_fish_prompt
    function fish_prompt
        set -l _ec $status
        if __phantom_has_feature path
            printf '\e]7;file://%s%s\a' (hostname) "$PWD"
        end
        if __phantom_has_feature title
            printf '\e]2;%s\a' (prompt_pwd)
        end
        if __phantom_has_feature cursor
            printf '\e[5 q'
        end
        printf '\e]133;A\a'
        __phantom_restore_status $_ec
        __phantom_orig_fish_prompt
        printf '\e]133;B\a'
    end
end

if __phantom_has_feature sudo
    function sudo --wraps sudo
        env TERM="$TERM" command sudo $argv
    end
end
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn elvish_integration() -> &'static str {
    r#"use str

fn -has-feature {|name|
  var raw = (get-env PHANTOM_SHELL_FEATURES)
  if (==s $raw '') {
    set raw = 'cursor,title,path'
  }
  var feats = ','$raw','
  if (str:contains $feats ',no-'$name',') {
    put $false
  } else {
    put (str:contains $feats ','$name',')
  }
}

var -last-exit = 0
var -in-cmd = $false

set edit:before-readline = [ $@edit:before-readline {
  if $-in-cmd {
    print "\e]133;D;"$-last-exit"\a"
    set -in-cmd = $false
  }
  if (-has-feature path) {
    print "\e]7;file://localhost"$pwd"\a"
  }
  if (-has-feature title) {
    print "\e]2;"$pwd"\a"
  }
  if (-has-feature cursor) {
    print "\e[5 q"
  }
  print "\e]133;A\a"
} ]

set edit:after-readline = [ $@edit:after-readline {|line|
  print "\e]133;B\a"
  if (-has-feature cursor) {
    print "\e[0 q"
  }
  if (-has-feature title) {
    print "\e]2;"$line"\a"
  }
  set -in-cmd = $true
  print "\e]133;C\a"
} ]

set edit:after-command = [ $@edit:after-command {|m|
  if (== $m[error] $nil) {
    set -last-exit = 0
  } else {
    set -last-exit = 1
  }
} ]
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn integration_dir() -> PathBuf {
    std::env::temp_dir().join("phantom-shell-integration")
}

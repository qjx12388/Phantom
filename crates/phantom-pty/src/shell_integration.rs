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
                "cursor" | "cursor:steady" => features.cursor = true,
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
    let cursor_steady = features.cursor
        && features_spec.is_some_and(|raw| {
            let mut steady = false;
            for token in raw.split(',').map(str::trim) {
                match token {
                    "cursor:steady" => steady = true,
                    "cursor" | "no-cursor" => steady = false,
                    _ => {}
                }
            }
            steady
        });
    let shell_name = Path::new(shell_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let mut feature_string = features.to_feature_string();
    if cursor_steady {
        feature_string.push_str(",cursor:steady");
    }

    let mut launch = ShellIntegrationLaunch::default();
    launch
        .env
        .push(("PHANTOM_SHELL_FEATURES".into(), feature_string));
    if let Ok(exe) = std::env::current_exe()
        && let Some(bin_dir) = exe.parent()
    {
        launch.env.push((
            "PHANTOM_BIN_DIR".into(),
            bin_dir.to_string_lossy().into_owned(),
        ));
    }

    if shell_name.contains("zsh") {
        let zdotdir = base_dir.join("zsh");
        if std::fs::create_dir_all(&zdotdir).is_ok() {
            // Remove legacy wrapper dotfiles if present so zsh reads user dotfiles directly.
            for stale in [".zprofile", ".zshrc", ".zlogin"] {
                let _ = std::fs::remove_file(zdotdir.join(stale));
            }
            let _ = write_file_atomic(&zdotdir.join(".zshenv"), zsh_zshenv());
            let _ = write_file_atomic(&zdotdir.join("phantom-integration"), zsh_integration());
            if let Some(orig_zdotdir) = std::env::var_os("ZDOTDIR") {
                launch.env.push((
                    "PHANTOM_ORIG_ZDOTDIR".into(),
                    orig_zdotdir.to_string_lossy().into_owned(),
                ));
            }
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
            launch.env.push((
                "PHANTOM_SHELL_INTEGRATION_XDG_DIR".into(),
                base_dir.to_string_lossy().into_owned(),
            ));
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
            launch.env.push((
                "PHANTOM_SHELL_INTEGRATION_XDG_DIR".into(),
                base_dir.to_string_lossy().into_owned(),
            ));
            launch
                .env
                .push(("XDG_DATA_DIRS".into(), prepend_xdg_data_dir(&base_dir)));
        }
    } else if shell_name == "nu" || shell_name.contains("nushell") {
        let nu_dir = base_dir.join("nushell").join("vendor").join("autoload");
        let nu_hook = nu_dir.join("phantom.nu");
        if std::fs::create_dir_all(&nu_dir).is_ok()
            && write_file_atomic(&nu_hook, nushell_integration()).is_ok()
        {
            launch.env.push((
                "PHANTOM_SHELL_INTEGRATION_XDG_DIR".into(),
                base_dir.to_string_lossy().into_owned(),
            ));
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
    r#"# Restore the original ZDOTDIR value if PHANTOM_ORIG_ZDOTDIR is set.
# Otherwise, unset the ZDOTDIR that was set during shell injection.
if [[ -n "${PHANTOM_ORIG_ZDOTDIR+X}" ]]; then
  'builtin' 'export' ZDOTDIR="$PHANTOM_ORIG_ZDOTDIR"
  'builtin' 'unset' 'PHANTOM_ORIG_ZDOTDIR'
else
  'builtin' 'unset' 'ZDOTDIR'
fi

{
  'builtin' 'typeset' _phantom_file=${ZDOTDIR-$HOME}"/.zshenv"
  [[ ! -r "$_phantom_file" ]] || 'builtin' 'source' '--' "$_phantom_file"
} always {
  if [[ -o 'interactive' ]]; then
    'builtin' 'typeset' _phantom_file="${${(%):-%x}:A:h}"/phantom-integration
    if [[ -r "$_phantom_file" ]]; then
      'builtin' 'autoload' '-Uz' '--' "$_phantom_file"
      "${_phantom_file:t}"
      'builtin' 'unfunction' '--' "${_phantom_file:t}"
    fi
  fi
  'builtin' 'unset' '_phantom_file'
}
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn zsh_integration() -> &'static str {
    r#"_entrypoint() {
  builtin emulate -L zsh -o no_warn_create_global -o no_aliases

  [[ -o interactive ]] || builtin return 0
  (( ! $+_phantom_state )) || builtin return 0

  if ! { builtin autoload -- is-at-least 2>/dev/null && is-at-least 5.1; }; then
    builtin return 0
  fi

  # 0: no OSC 133 [AC] marks written yet.
  # 1: last OSC 133 C has not been closed with D yet.
  # 2: prompt mark emitted.
  builtin typeset -gi _phantom_state

  builtin typeset -gi _phantom_fd
  {
    builtin zmodload zsh/system && (( $+builtins[sysopen] )) && {
      { [[ -w $TTY ]] && builtin sysopen -o cloexec -wu _phantom_fd -- $TTY } ||
      { [[ -w /dev/tty ]] && builtin sysopen -o cloexec -wu _phantom_fd -- /dev/tty }
    }
  } 2>/dev/null || (( _phantom_fd = 1 ))

  builtin typeset -ag precmd_functions
  precmd_functions+=(_phantom_deferred_init)
}

_phantom_deferred_init() {
  builtin emulate -L zsh -o no_warn_create_global -o no_aliases

  __phantom_has_feature() {
    case ",${PHANTOM_SHELL_FEATURES:-cursor,title,path}," in
      *",no-$1,"*) builtin return 1 ;;
      *",$1,"*|*",$1:"*) builtin return 0 ;;
      *) builtin return 1 ;;
    esac
  }

  _phantom_precmd() {
    builtin local -i cmd_status=$?
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases

    if ! builtin zle; then
      if (( _phantom_state == 1 )); then
        builtin print -nu $_phantom_fd '\e]133;D;'$cmd_status';aid='$$'\a'
        (( _phantom_state = 2 ))
      elif (( _phantom_state == 2 )); then
        builtin print -nu $_phantom_fd '\e]133;D;aid='$$'\a'
      fi
    fi

    builtin local mark1=$'%{\e]133;A;cl=line;aid='$$$'\a%}'
    if [[ -o prompt_percent ]]; then
      builtin typeset -g precmd_functions
      if [[ ${precmd_functions[-1]} == _phantom_precmd ]]; then
        builtin local ps1_changed=0
        if [[ -n ${_phantom_saved_ps1+x} ]]; then
          if [[ $PS1 == $_phantom_marked_ps1 ]]; then
            PS1=$_phantom_saved_ps1
            PS2=$_phantom_saved_ps2
          elif [[ $PS1 != $_phantom_saved_ps1 ]]; then
            ps1_changed=1
          fi
        fi

        _phantom_saved_ps1=$PS1
        _phantom_saved_ps2=$PS2

        builtin local mark2=$'%{\e]133;P;k=s\a%}'
        builtin local markB=$'%{\e]133;B\a%}'
        [[ $PS1 == *[^%]% || $PS1 == % ]] && PS1=$PS1%
        PS1=${mark1}${PS1}${markB}

        if (( ! ps1_changed )) && [[ $PS1 == *$'\n'* ]]; then
          PS1=${PS1//$'\n'/$'\n'${mark2}}
        fi

        [[ $PS2 == *[^%]% || $PS2 == % ]] && PS2=$PS2%
        PS2=${mark2}${PS2}${markB}

        _phantom_marked_ps1=$PS1
        (( _phantom_state = 2 ))
      else
        precmd_functions=(${precmd_functions:#_phantom_precmd} _phantom_precmd)
        if ! builtin zle; then
          builtin print -rnu $_phantom_fd -- $mark1[3,-3]
          (( _phantom_state = 2 ))
        fi
      fi
    elif ! builtin zle; then
      builtin print -rnu $_phantom_fd -- $mark1[3,-3]
      (( _phantom_state = 2 ))
    fi
  }

  _phantom_preexec() {
    builtin emulate -L zsh -o no_warn_create_global -o no_aliases

    if [[ -n ${_phantom_saved_ps1+x} && $PS1 == $_phantom_marked_ps1 ]]; then
      PS1=$_phantom_saved_ps1
      PS2=$_phantom_saved_ps2
    fi

    builtin print -nu $_phantom_fd '\e]133;C\a'
    (( _phantom_state = 1 ))
  }

  _phantom_report_pwd() {
    builtin print -rnu $_phantom_fd -- \
      $'\e]7;file://'"${HOST//[[:cntrl:]]}""${PWD//[[:cntrl:]]}"$'\a'
  }
  chpwd_functions=(${chpwd_functions[@]} "_phantom_report_pwd")
  functions[_phantom_precmd]+="
    _phantom_report_pwd"
  _phantom_report_pwd

  if __phantom_has_feature title; then
    _phantom_set_prompt_title() {
      builtin local _title="${(%):-%(4~|…/%3~|%~)}"
      builtin print -rnu $_phantom_fd -- $'\e]2;'"${_title//[[:cntrl:]]}"$'\a'
    }
    functions[_phantom_precmd]+="
      _phantom_set_prompt_title"
    functions[_phantom_preexec]+="
      builtin print -rnu $_phantom_fd -- \$'\\e]2;'\"\${1//[[:cntrl:]]}\"\$'\\a'"
  fi

  if __phantom_has_feature cursor; then
    _phantom_zle_line_init _phantom_zle_line_finish _phantom_zle_keymap_select() {
      builtin local steady=0
      [[ ",${PHANTOM_SHELL_FEATURES-}," == *",cursor:steady,"* ]] && steady=1
      case ${KEYMAP-} in
        vicmd|visual) builtin print -nu "$_phantom_fd" "\e[$(( 1 + steady )) q" ;;
        *)            builtin print -nu "$_phantom_fd" "\e[$(( 5 + steady )) q" ;;
      esac
    }
    functions[_phantom_preexec]+="
      builtin print -nu $_phantom_fd '\\e[0 q'"
  fi

  (( $+functions[_phantom_zle_line_init] )) || _phantom_zle_line_init() { builtin true; }
  functions[_phantom_zle_line_init]="
    if [[ \$PS1 != *$'%{\\e]133;A'* ]]; then
      builtin print -nu \$_phantom_fd '\\e]133;P;k=i\\a\\e]133;B\\a'
    fi
  "${functions[_phantom_zle_line_init]}

  if __phantom_has_feature path && [[ -n "${PHANTOM_BIN_DIR-}" ]]; then
    if [[ ":$PATH:" != *":$PHANTOM_BIN_DIR:"* ]]; then
      builtin export PATH="$PATH:$PHANTOM_BIN_DIR"
    fi
  fi

  if __phantom_has_feature sudo && [[ -n "${TERMINFO-}" ]]; then
    sudo() {
      builtin local sudo_has_sudoedit_flags="no"
      builtin local arg
      for arg in "$@"; do
        if [[ "$arg" == "-e" || "$arg" == "--edit" ]]; then
          sudo_has_sudoedit_flags="yes"
          builtin break
        fi
        if [[ "$arg" != -* && "$arg" != *=* ]]; then
          builtin break
        fi
      done
      if [[ "$sudo_has_sudoedit_flags" == "yes" ]]; then
        builtin command sudo "$@"
      else
        builtin command sudo --preserve-env=TERMINFO "$@"
      fi
    }
  fi

  if __phantom_has_feature ssh-env || __phantom_has_feature ssh-terminfo; then
    ssh() {
      builtin local has_env=0 has_ti=0 skip_ti=0 expect_val=0 after_dd=0 dest="" arg
      __phantom_has_feature ssh-env && has_env=1
      __phantom_has_feature ssh-terminfo && has_ti=1
      if (( has_ti )) && [[ -n "${TERM-}" && "$TERM" != "xterm-256color" && "$TERM" != "xterm" && "$TERM" != screen* && "$TERM" != tmux* && "$TERM" != "dumb" ]]; then
        for arg in "$@"; do
          if (( expect_val )); then
            expect_val=0
            continue
          fi
          if (( after_dd )); then
            dest="$arg"
            break
          fi
          case "$arg" in
            --) after_dd=1; continue ;;
            -V|-G|-O) skip_ti=1; break ;;
            -B|-b|-c|-D|-E|-e|-F|-I|-i|-J|-L|-l|-m|-o|-p|-Q|-R|-S|-W|-w) expect_val=1; continue ;;
            -*) continue ;;
            *) dest="$arg"; break ;;
          esac
        done
        if (( ! skip_ti )) && [[ -n "$dest" ]] && builtin command -v infocmp >/dev/null 2>&1; then
          builtin local cache_file="${XDG_CACHE_HOME:-$HOME/.cache}/phantom/ssh-cache"
          if [[ -f "$cache_file" ]] && builtin command grep -Fxq -- "$dest" "$cache_file" 2>/dev/null; then
            builtin command ssh "$@"
            builtin return $?
          fi
          if builtin command infocmp -x "$TERM" 2>/dev/null | builtin command ssh -o BatchMode=yes -o ConnectTimeout=5 "$dest" 'mkdir -p ~/.terminfo && tic -x -' >/dev/null 2>&1; then
            builtin command mkdir -p "${cache_file:h}" 2>/dev/null && builtin printf '%s\n' "$dest" >> "$cache_file"
            builtin command ssh "$@"
            builtin return $?
          fi
        fi
      fi
      if (( has_env )); then
        TERM=xterm-256color builtin command ssh "$@"
      else
        builtin command ssh "$@"
      fi
    }
  fi

  builtin local hook func widget orig_widget flag
  for hook in line-init line-finish keymap-select; do
    func=_phantom_zle_${hook/-/_}
    (( $+functions[$func] )) || builtin continue
    widget=zle-$hook
    if [[ ${widgets[$widget]-} == user:azhw:* && $+functions[add-zle-hook-widget] -eq 1 ]]; then
      add-zle-hook-widget $hook $func
    else
      if (( $+widgets[$widget] )); then
        orig_widget=._phantom_orig_$widget
        builtin zle -A $widget $orig_widget
        if [[ $widgets[$widget] == user:* ]]; then
          flag=
        else
          flag=w
        fi
        functions[$func]+="
          builtin zle $orig_widget -N$flag -- \"\$@\""
      fi
      builtin zle -N $widget $func
    fi
  done

  if (( $+functions[_phantom_preexec] )); then
    builtin typeset -ag preexec_functions
    preexec_functions+=(_phantom_preexec)
  fi

  builtin typeset -ag precmd_functions
  if (( $+functions[_phantom_precmd] )); then
    precmd_functions=(${precmd_functions:#_phantom_deferred_init} _phantom_precmd)
    _phantom_precmd
  else
    precmd_functions=(${precmd_functions:#_phantom_deferred_init})
  fi

  builtin unfunction _phantom_deferred_init
}

_entrypoint
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn bash_rc() -> &'static str {
    r#"if [[ "$-" != *i* ]]; then builtin return; fi

if [[ "${PHANTOM_BASH_LOGIN:-0}" == "1" ]]; then
  [ -r /etc/profile ] && builtin source /etc/profile
  for __phantom_rcfile in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
    if [ -r "$__phantom_rcfile" ]; then
      builtin source "$__phantom_rcfile"
      break
    fi
  done
  builtin unset __phantom_rcfile
else
  for __phantom_rcfile in /etc/bash.bashrc /etc/bash/bashrc /etc/bashrc; do
    if [ -r "$__phantom_rcfile" ]; then
      builtin source "$__phantom_rcfile"
      break
    fi
  done
  [ -r "$HOME/.bashrc" ] && builtin source "$HOME/.bashrc"
  builtin unset __phantom_rcfile
fi
builtin unset PHANTOM_BASH_LOGIN PHANTOM_BASH_HOOK

__phantom_has_feature() {
  case ",${PHANTOM_SHELL_FEATURES:-cursor,title,path}," in
    *",no-$1,"*) return 1 ;;
    *",$1,"*|*",$1:"*) return 0 ;;
    *) return 1 ;;
  esac
}

if __phantom_has_feature path && [[ -n "${PHANTOM_BIN_DIR:-}" ]]; then
  if [[ ":$PATH:" != *":$PHANTOM_BIN_DIR:"* ]]; then
    builtin export PATH="$PATH:$PHANTOM_BIN_DIR"
  fi
fi

if __phantom_has_feature sudo && [[ -n "${TERMINFO:-}" ]]; then
  sudo() {
    builtin local sudo_has_sudoedit_flags="no"
    builtin local arg
    for arg in "$@"; do
      if [[ "$arg" == "-e" || "$arg" == "--edit" ]]; then
        sudo_has_sudoedit_flags="yes"
        builtin break
      fi
      if [[ "$arg" != -* && "$arg" != *=* ]]; then
        builtin break
      fi
    done
    if [[ "$sudo_has_sudoedit_flags" == "yes" ]]; then
      builtin command sudo "$@"
    else
      builtin command sudo --preserve-env=TERMINFO "$@"
    fi
  }
fi

if __phantom_has_feature ssh-env || __phantom_has_feature ssh-terminfo; then
  ssh() {
    builtin local has_env=0 has_ti=0 skip_ti=0 expect_val=0 after_dd=0 dest="" arg cache_file cache_dir
    __phantom_has_feature ssh-env && has_env=1
    __phantom_has_feature ssh-terminfo && has_ti=1
    if (( has_ti )) && [[ -n "${TERM:-}" && "$TERM" != "xterm-256color" && "$TERM" != "xterm" && "$TERM" != screen* && "$TERM" != tmux* && "$TERM" != "dumb" ]]; then
      for arg in "$@"; do
        if (( expect_val )); then
          expect_val=0
          continue
        fi
        if (( after_dd )); then
          dest="$arg"
          break
        fi
        case "$arg" in
          --) after_dd=1; continue ;;
          -V|-G|-O) skip_ti=1; break ;;
          -B|-b|-c|-D|-E|-e|-F|-I|-i|-J|-L|-l|-m|-o|-p|-Q|-R|-S|-W|-w) expect_val=1; continue ;;
          -*) continue ;;
          *) dest="$arg"; break ;;
        esac
      done
      if (( ! skip_ti )) && [[ -n "$dest" ]] && builtin command -v infocmp >/dev/null 2>&1; then
        cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/phantom"
        cache_file="$cache_dir/ssh-cache"
        if [[ -f "$cache_file" ]] && builtin command grep -Fxq -- "$dest" "$cache_file" 2>/dev/null; then
          builtin command ssh "$@"
          return $?
        fi
        if builtin command infocmp -x "$TERM" 2>/dev/null | builtin command ssh -o BatchMode=yes -o ConnectTimeout=5 "$dest" 'mkdir -p ~/.terminfo && tic -x -' >/dev/null 2>&1; then
          builtin command mkdir -p "$cache_dir" 2>/dev/null && builtin printf '%s\n' "$dest" >> "$cache_file"
          builtin command ssh "$@"
          return $?
        fi
      fi
    fi
    if (( has_env )); then
      TERM=xterm-256color builtin command ssh "$@"
    else
      builtin command ssh "$@"
    fi
  }
fi

_phantom_executing=""
_phantom_last_reported_cwd=""
_phantom_ready=0

__phantom_precmd() {
  builtin local ret="${1:-$?}"
  builtin local aid="${BASHPID:-$$}"
  _phantom_ready=0

  if [[ "$_phantom_executing" != "0" ]]; then
    if [[ -n "${_PHANTOM_SAVE_PS1+x}" && "$PS1" == "$_PHANTOM_MARKED_PS1" ]]; then
      PS1="$_PHANTOM_SAVE_PS1"
      PS2="$_PHANTOM_SAVE_PS2"
    fi
    _PHANTOM_SAVE_PS1="$PS1"
    _PHANTOM_SAVE_PS2="$PS2"

    PS1='\[\e]133;P;k=i\a\]'$PS1'\[\e]133;B\a\]'
    PS2='\[\e]133;P;k=s\a\]'$PS2'\[\e]133;B\a\]'

    if [[ "$PS1" == *"\n"* ]]; then
      PS1="${PS1//\\n/\\n$'\\[\\e]133;P;k=s\\a\\]'}"
    fi

    if __phantom_has_feature cursor; then
      builtin local cursor=5
      case ",${PHANTOM_SHELL_FEATURES:-}," in
        *",cursor:steady,"*) cursor=6 ;;
      esac
      [[ "$PS1" != *"\[\e[${cursor} q\]"* ]] && PS1="${PS1}\[\e[${cursor} q\]"
      [[ "${PS0:-}" != *'\e[0 q'* ]] && PS0="${PS0:-}"'\e[0 q'
    fi

    if __phantom_has_feature title; then
      PS1="${PS1}"'\[\e]2;\w\a\]'
    fi
    _PHANTOM_MARKED_PS1="$PS1"
  fi

  if [[ -n "$_phantom_executing" && "$_phantom_executing" != "0" ]]; then
    builtin printf '\e]133;D;%s;aid=%s\a' "$ret" "$aid"
  fi

  if [[ -n "${BLE_VERSION-}" ]]; then
    builtin printf '\e]133;P;k=i\a'
  else
    builtin printf '\e]133;A;redraw=last;cl=line;aid=%s\a' "$aid"
  fi

  if [[ "$_phantom_last_reported_cwd" != "$PWD" ]]; then
    _phantom_last_reported_cwd="$PWD"
    builtin printf '\e]7;file://%s%s\a' "${HOSTNAME//[[:cntrl:]]/}" "${PWD//[[:cntrl:]]/}"
  fi

  _phantom_executing=0
  return "$ret"
}

__phantom_preexec() {
  builtin local cmd="$1"
  PS1="$_PHANTOM_SAVE_PS1"
  PS2="$_PHANTOM_SAVE_PS2"

  if __phantom_has_feature cursor; then
    builtin printf '\e[0 q'
  fi
  if [[ -n "$cmd" ]] && __phantom_has_feature title; then
    builtin printf '\e]2;%s\a' "${cmd//[[:cntrl:]]/}"
  fi
  builtin printf '\e]133;C\a'
  _phantom_executing=1
}

__phantom_restore_status() {
  builtin return "$1"
}

if (( BASH_VERSINFO[0] > 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] >= 4) )); then
  __phantom_preexec_hook() {
    builtin local cmd
    cmd=$(LC_ALL=C HISTTIMEFORMAT='' builtin history 1)
    cmd="${cmd#*[[:digit:]][* ] }"
    [[ -n "$cmd" ]] && __phantom_preexec "$cmd"
  }

  __phantom_hook() {
    builtin local ret="${__phantom_status:-$?}"
    builtin unset __phantom_status
    __phantom_precmd "$ret"

    if [[ "${PS0:-}" != *"__phantom_preexec_hook"* ]]; then
      if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 3) )); then
        PS0+='${ __phantom_preexec_hook; }'
      else
        PS0+='${_phantom_executing:$((_phantom_executing=1)):0}$(__phantom_preexec_hook >/dev/tty)'
      fi
    fi
  }

  if [[ "${PROMPT_COMMAND[*]:-}" != *"__phantom_hook 2>/dev/null"* ]]; then
    if [[ -z "${PROMPT_COMMAND[*]:-}" ]]; then
      if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
        PROMPT_COMMAND=("__phantom_hook 2>/dev/null")
      else
        PROMPT_COMMAND="__phantom_hook 2>/dev/null"
      fi
    elif [[ $(builtin declare -p PROMPT_COMMAND 2>/dev/null) == "declare -a"* ]]; then
      PROMPT_COMMAND+=("__phantom_hook 2>/dev/null")
    else
      PROMPT_COMMAND='__phantom_status=$?;if builtin declare -F __phantom_restore_status >/dev/null;then __phantom_restore_status "$__phantom_status";else (exit "$__phantom_status");fi;'"${PROMPT_COMMAND}"
      [[ "${PROMPT_COMMAND}" =~ (\;[[:space:]]*|$'\n')$ ]] || PROMPT_COMMAND+=";"
      PROMPT_COMMAND+="__phantom_hook 2>/dev/null"
    fi
  fi
else
  # Bash 3.2 (macOS /bin/bash) lacks PS0; use PROMPT_COMMAND + DEBUG trap.
  __phantom_postcmd() {
    _phantom_ready=1
  }
  __phantom_debug_preexec() {
    [[ -n "${COMP_LINE:-}" ]] && return
    (( _phantom_ready )) || return
    case "$BASH_COMMAND" in
      __phantom_*|"$PROMPT_COMMAND") return ;;
    esac
    _phantom_ready=0
    __phantom_preexec "$BASH_COMMAND"
  }
  if [[ -n "${PROMPT_COMMAND:-}" ]]; then
    PROMPT_COMMAND="__phantom_precmd;${PROMPT_COMMAND};__phantom_postcmd"
  else
    PROMPT_COMMAND="__phantom_precmd;__phantom_postcmd"
  fi
  trap '__phantom_debug_preexec' DEBUG
fi
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn fish_integration() -> &'static str {
    r#"function phantom_restore_xdg_data_dir -d "restore the original XDG_DATA_DIR value"
    if not set -q PHANTOM_SHELL_INTEGRATION_XDG_DIR
        return
    end
    if not set -q XDG_DATA_DIRS
        set --erase PHANTOM_SHELL_INTEGRATION_XDG_DIR
        return
    end
    set --function --path xdg_data_dirs "$XDG_DATA_DIRS"
    if set --function index (contains --index "$PHANTOM_SHELL_INTEGRATION_XDG_DIR" $xdg_data_dirs)
        set --erase --function xdg_data_dirs[$index]
    end
    if set -q xdg_data_dirs[1]
        set --global --export --unpath XDG_DATA_DIRS "$xdg_data_dirs"
    else
        set --erase --global XDG_DATA_DIRS
    end
    set --erase PHANTOM_SHELL_INTEGRATION_XDG_DIR
end

function phantom_exit -d "exit the shell integration setup"
    functions -e phantom_restore_xdg_data_dir
    functions -e phantom_exit
    exit 0
end

phantom_restore_xdg_data_dir
status --is-interactive || phantom_exit

function __phantom_setup --on-event fish_prompt -d "Setup phantom integration"
    functions -e __phantom_setup

    set --local features (string split , -- "$PHANTOM_SHELL_FEATURES")

    set -l fish_major 0
    set -l fish_minor 0
    if set -q version[1]
        set -l fish_ver (string match -r '(\d+)\.(\d+)' -- $version[1])
        if set -q fish_ver[2]; and test -n "$fish_ver[2]"
            set fish_major "$fish_ver[2]"
        end
        if set -q fish_ver[3]; and test -n "$fish_ver[3]"
            set fish_minor "$fish_ver[3]"
        end
    end

    set -g __phantom_prompt_start_mark "\e]133;A;aid=$fish_pid\a"
    if test "$fish_major" -gt 4; or test "$fish_major" -eq 4 -a "$fish_minor" -ge 1
        set -g __phantom_prompt_start_mark "\e]133;A;click_events=1;aid=$fish_pid\a"
    end

    if contains cursor $features; or contains cursor:steady $features
        set -l cursor 5
        contains cursor:steady $features; and set cursor 6

        function __phantom_set_cursor_beam --on-event fish_prompt -V cursor -d "Set cursor shape"
            if not functions -q fish_vi_cursor_handle
                echo -en "\e[$cursor q"
            end
        end
        function __phantom_reset_cursor --on-event fish_preexec -d "Reset cursor shape"
            if not functions -q fish_vi_cursor_handle
                echo -en "\e[0 q"
            end
        end
    end

    if contains title $features
        function __phantom_set_prompt_title --on-event fish_prompt -d "Set title to cwd"
            printf '\e]2;%s\a' (string replace -ra '[\x00-\x1f\x7f]' '' -- (prompt_pwd))
        end
        function __phantom_set_cmd_title --on-event fish_preexec -d "Set title to command"
            printf '\e]2;%s\a' (string replace -ra '[\x00-\x1f\x7f]' '' -- (string sub -l 120 -- "$argv[1]"))
        end
    end

    if contains path $features; and test -n "$PHANTOM_BIN_DIR"
        fish_add_path --global --path --append "$PHANTOM_BIN_DIR"
    end

    if contains sudo $features; and test -n "$TERMINFO"; and test file = (type -t sudo 2> /dev/null; or echo "x")
        function sudo -d "Wrap sudo to preserve terminfo"
            set --function sudo_has_sudoedit_flags no
            for arg in $argv
                if string match -q -- -e "$arg"; or string match -q -- --edit "$arg"
                    set --function sudo_has_sudoedit_flags yes
                    break
                end
                if not string match -r -q -- "^-" "$arg"; and not string match -r -q -- "=" "$arg"
                    break
                end
            end
            if test "$sudo_has_sudoedit_flags" = yes
                command sudo $argv
            else
                command sudo --preserve-env=TERMINFO $argv
            end
        end
    end

    if contains ssh-env $features; or contains ssh-terminfo $features
        function ssh --wraps=ssh --description "SSH wrapper with Phantom integration"
            set -l feats (string split ',' -- "$PHANTOM_SHELL_FEATURES")
            set -l has_env 0
            set -l has_ti 0
            contains ssh-env $feats; and set has_env 1
            contains ssh-terminfo $feats; and set has_ti 1
            if test $has_ti -eq 1; and test -n "$TERM"; and not string match -rq '^(xterm-256color|xterm|screen.*|tmux.*|dumb)$' -- "$TERM"; and command -q infocmp
                set -l skip_ti 0
                set -l expect_val 0
                set -l after_dd 0
                set -l dest ""
                for arg in $argv
                    if test $expect_val -eq 1
                        set expect_val 0
                        continue
                    end
                    if test $after_dd -eq 1
                        set dest "$arg"
                        break
                    end
                    switch "$arg"
                        case '--'
                            set after_dd 1
                            continue
                        case '-V' '-G' '-O'
                            set skip_ti 1
                            break
                        case '-B' '-b' '-c' '-D' '-E' '-e' '-F' '-I' '-i' '-J' '-L' '-l' '-m' '-o' '-p' '-Q' '-R' '-S' '-W' '-w'
                            set expect_val 1
                            continue
                        case '-*'
                            continue
                        case '*'
                            set dest "$arg"
                            break
                    end
                end
                if test $skip_ti -eq 0; and test -n "$dest"
                    set -l cache_dir "$HOME/.cache/phantom"
                    if set -q XDG_CACHE_HOME; and test -n "$XDG_CACHE_HOME"
                        set cache_dir "$XDG_CACHE_HOME/phantom"
                    end
                    set -l cache_file "$cache_dir/ssh-cache"
                    if test -f "$cache_file"; and grep -Fxq -- "$dest" "$cache_file" 2>/dev/null
                        command ssh $argv
                        return $status
                    end
                    if infocmp -x "$TERM" 2>/dev/null | command ssh -o BatchMode=yes -o ConnectTimeout=5 "$dest" 'mkdir -p ~/.terminfo && tic -x -' >/dev/null 2>&1
                        mkdir -p "$cache_dir" 2>/dev/null; and printf '%s\n' "$dest" >> "$cache_file"
                        command ssh $argv
                        return $status
                    end
                end
            end
            if test $has_env -eq 1
                env TERM=xterm-256color command ssh $argv
            else
                command ssh $argv
            end
        end
    end

    set -g __phantom_prompt_state prompt-start

    function __phantom_mark_prompt_start --on-event fish_prompt --on-event fish_posterror
        if test "$__phantom_prompt_state" != prompt-start
            echo -en "\e]133;D;aid=$fish_pid\a"
        end
        set --global __phantom_prompt_state prompt-start
        echo -en $__phantom_prompt_start_mark
    end

    function __phantom_mark_output_start --on-event fish_preexec
        set --global __phantom_prompt_state pre-exec
        echo -en "\e]133;C\a"
    end

    function __phantom_mark_output_end --on-event fish_postexec
        set --global __phantom_prompt_state post-exec
        echo -en "\e]133;D;$status;aid=$fish_pid\a"
    end

    function __phantom_update_cwd_osc --on-variable PWD -d 'Notify capable terminals when $PWD changes'
        if status --is-command-substitution || set -q INSIDE_EMACS
            return
        end
        printf '\e]7;file://%s%s\a' $hostname (string escape --style=url $PWD)
    end

    set --global fish_handle_reflow 1

    if contains cursor $features; or contains cursor:steady $features
        __phantom_set_cursor_beam
    end
    if contains title $features
        __phantom_set_prompt_title
    end
    echo -en $__phantom_prompt_start_mark
    __phantom_update_cwd_osc
end

phantom_exit
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn elvish_integration() -> &'static str {
    r#"{
  use platform
  use str

  if (and (has-env PHANTOM_SHELL_INTEGRATION_XDG_DIR) (has-env XDG_DATA_DIRS)) {
    set-env XDG_DATA_DIRS (str:replace $E:PHANTOM_SHELL_INTEGRATION_XDG_DIR":" "" $E:XDG_DATA_DIRS)
    unset-env PHANTOM_SHELL_INTEGRATION_XDG_DIR
  }

  var features = [(str:split ',' $E:PHANTOM_SHELL_FEATURES)]
  fn set-prompt-state {|new| set-env __phantom_prompt_state $new }

  fn mark-prompt-start {
    if (and (has-env __phantom_prompt_state) (not-eq $E:__phantom_prompt_state 'prompt-start')) {
      printf "\e]133;D;aid="$pid"\a"
    }
    set-prompt-state 'prompt-start'
    printf "\e]133;A;aid="$pid"\a"
    if (has-value $features title) {
      printf "\e]2;%s\a" $pwd
    }
  }

  fn mark-output-start {|cmd|
    set-prompt-state 'pre-exec'
    if (has-value $features title) {
      printf "\e]2;%s\a" $cmd
    }
    printf "\e]133;C\a"
  }

  fn mark-output-end {|cmd-info|
    set-prompt-state 'post-exec'
    var exit-status = 0
    if (not-eq $nil $cmd-info[error]) {
      set exit-status = 1
      if (has-key $cmd-info[error] reason) {
        if (has-key $cmd-info[error][reason] exit-status) {
          set exit-status = $cmd-info[error][reason][exit-status]
        }
      }
    }
    printf "\e]133;D;"$exit-status";aid="$pid"\a"
  }

  fn sudo-with-terminfo {|@args|
    var sudoedit = $false
    for arg $args {
      if (str:has-prefix $arg --) {
        if (eq $arg --edit) {
          set sudoedit = $true
          break
        }
      } elif (str:has-prefix $arg -) {
        if (str:contains (str:trim-prefix $arg -) e) {
          set sudoedit = $true
          break
        }
      } elif (not (str:contains $arg =)) {
        break
      }
    }
    if (not $sudoedit) { set args = [ --preserve-env=TERMINFO $@args ] }
    (external sudo) $@args
  }

  fn ssh-integration {|@args|
    var has-env = (has-value $features ssh-env)
    var has-ti = (has-value $features ssh-terminfo)
    if (and $has-ti (has-env TERM) (not (has-value [xterm-256color xterm dumb] $E:TERM)) (has-external infocmp)) {
      var expect-val = $false
      var after-dd = $false
      var skip-ti = $false
      var dest = ''
      for arg $args {
        if $expect-val {
          set expect-val = $false
          continue
        }
        if $after-dd {
          set dest = $arg
          break
        }
        if (eq $arg --) {
          set after-dd = $true
          continue
        } elif (has-value [-V -G -O] $arg) {
          set skip-ti = $true
          break
        } elif (has-value [-B -b -c -D -E -e -F -I -i -J -L -l -m -o -p -Q -R -S -W -w] $arg) {
          set expect-val = $true
          continue
        } elif (str:has-prefix $arg -) {
          continue
        } else {
          set dest = $arg
          break
        }
      }
      if (and (not $skip-ti) (not-eq $dest '')) {
        var ok = ?(infocmp -x $E:TERM 2>/dev/null | (external ssh) -o BatchMode=yes -o ConnectTimeout=5 $dest 'mkdir -p ~/.terminfo && tic -x -' >/dev/null 2>&1)
        if $ok {
          (external ssh) $@args
          return
        }
      }
    }
    if $has-env {
      var had-term = (has-env TERM)
      var prev-term = ''
      if $had-term { set prev-term = $E:TERM }
      set-env TERM xterm-256color
      try {
        (external ssh) $@args
      } finally {
        if $had-term {
          set-env TERM $prev-term
        } else {
          unset-env TERM
        }
      }
    } else {
      (external ssh) $@args
    }
  }

  defer {
    mark-prompt-start
  }

  set edit:before-readline = (conj $edit:before-readline $mark-prompt-start~)
  set edit:after-readline  = (conj $edit:after-readline $mark-output-start~)
  set edit:after-command   = (conj $edit:after-command $mark-output-end~)

  if (or (has-value $features cursor) (has-value $features cursor:steady)) {
    var cursor = "5"
    if (has-value $features cursor:steady) {
      set cursor = "6"
    }
    fn beam  { printf "\e["$cursor" q" }
    fn reset { printf "\e[0 q" }
    set edit:before-readline = (conj $edit:before-readline $beam~)
    set edit:after-readline  = (conj $edit:after-readline {|_| reset })
  }
  if (and (has-value $features path) (has-env PHANTOM_BIN_DIR)) {
    if (not (has-value $paths $E:PHANTOM_BIN_DIR)) {
      set paths = [$@paths $E:PHANTOM_BIN_DIR]
    }
  }
  if (and (has-value $features sudo) (has-env TERMINFO) (not-eq "" $E:TERMINFO) (has-external sudo)) {
    edit:add-var sudo~ $sudo-with-terminfo~
  }
  if (and (or (has-value $features ssh-env) (has-value $features ssh-terminfo)) (has-external ssh)) {
    edit:add-var ssh~ $ssh-integration~
  }

  fn report-pwd { printf "\e]7;file://%s%s\a" (platform:hostname) $pwd }
  set after-chdir = (conj $after-chdir {|_| report-pwd })
  report-pwd
}
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn nushell_integration() -> &'static str {
    r#"# Phantom shell integration for Nushell (aligned with Ghostty 1.4.0)
export module phantom {
  def has_feature [feature: string] {
    $feature in ($env.PHANTOM_SHELL_FEATURES? | default "" | split row ',')
  }

  @complete external
  export def --wrapped ssh [...args] {
    let has_env = (has_feature "ssh-env")
    let has_ti = (has_feature "ssh-terminfo")
    if not ($has_env or $has_ti) {
      ^ssh ...$args
      return
    }
    if $has_env {
      with-env { TERM: "xterm-256color" } {
        ^ssh ...$args
      }
    } else {
      ^ssh ...$args
    }
  }

  @complete external
  export def --wrapped sudo [...args] {
    mut sudo_args = $args
    if (has_feature "sudo") and (($env.TERMINFO? | default "") != "") {
      let sudo_options = (
        $args | take until {|arg|
          not (($arg | str starts-with "-") or ($arg | str contains "="))
        }
      )
      if (not ("-e" in $sudo_options or "--edit" in $sudo_options)) {
        $sudo_args = ($args | prepend "--preserve-env=TERMINFO")
      }
    }
    ^sudo ...$sudo_args
  }
}

if ("path" in ($env.PHANTOM_SHELL_FEATURES? | default "" | split row ',')) and (($env.PHANTOM_BIN_DIR? | default "") != "") {
  if not ($env.PHANTOM_BIN_DIR in $env.PATH) {
    $env.PATH = ($env.PATH | append $env.PHANTOM_BIN_DIR)
  }
}

if 'PHANTOM_SHELL_INTEGRATION_XDG_DIR' in $env {
  if 'XDG_DATA_DIRS' in $env {
    $env.XDG_DATA_DIRS = ($env.XDG_DATA_DIRS | str replace $"($env.PHANTOM_SHELL_INTEGRATION_XDG_DIR):" "")
  }
  hide-env PHANTOM_SHELL_INTEGRATION_XDG_DIR
}
"#
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub fn integration_dir() -> PathBuf {
    std::env::temp_dir().join("phantom-shell-integration")
}

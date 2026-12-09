# Bash reads this file for supermux panes using the themed prompt.
if [[ -r ~/.bashrc ]]; then
    source ~/.bashrc
fi

__supermux_capture_prompt_status() {
    __supermux_prompt_status=$?
    return "$__supermux_prompt_status"
}

__supermux_prompt_segment() {
    local next_color=$1 label=$2
    if [[ -n $previous_color ]]; then
        PS1+="\\[\\e[0;38;${previous_color};48;${next_color}m\\]"
    fi
    if [[ -n $__supermux_color_text ]]; then
        PS1+="\\[\\e[0;38;${__supermux_color_text};48;${next_color}m\\] $label "
    else
        # Reverse video uses the pane background as ink, including in light themes.
        PS1+="\\[\\e[0;7;38;${next_color}m\\] $label "
    fi
    previous_color=$next_color
}

__supermux_render_prompt() {
    local record branch='' oid='' ahead=+0 behind=-0 stashed=0
    local staged=0 modified=0 untracked=0 conflicts=0 markers='' color=$__supermux_color_git_clean
    local previous_color=''

    __supermux_prompt_cwd=$PWD
    if [[ -n ${HOME:-} ]]; then
        if [[ $PWD == "$HOME" ]]; then
            __supermux_prompt_cwd='~'
        elif [[ $PWD == "${HOME%/}/"* ]]; then
            __supermux_prompt_cwd="~${PWD#"${HOME%/}"}"
        fi
    fi
    __supermux_prompt_cwd=${__supermux_prompt_cwd//[[:cntrl:]]/?}

    # Keep path and ref names in variables so Bash won't parse them as prompt code.
    PS1='\[\e]133;A\a\]'
    if (( __supermux_show_context )); then
        __supermux_prompt_segment "$__supermux_color_context" '\u@\h'
    fi
    __supermux_prompt_segment "$__supermux_color_directory" '${__supermux_prompt_cwd}'
    while IFS= read -r -d '' record; do
        case $record in
            '# branch.head '*) branch=${record#\# branch.head } ;;
            '# branch.oid '*) oid=${record#\# branch.oid } ;;
            '# branch.ab '*) IFS=' ' read -r ahead behind <<< "${record#\# branch.ab }" ;;
            '# stash '*) stashed=${record#\# stash } ;;
            '1 '*|'2 '*)
                if [[ ${record:2:1} != . ]]; then ((++staged)); fi
                if [[ ${record:3:1} != . ]]; then ((++modified)); fi
                if [[ $record == '2 '* ]]; then
                    IFS= read -r -d '' record || break
                fi
                ;;
            'u '*) ((++conflicts)) ;;
            '? '*) ((++untracked)) ;;
        esac
    done < <(LC_ALL=C GIT_OPTIONAL_LOCKS=0 command git status --porcelain=v2 \
        --branch --ahead-behind --show-stash --untracked-files=normal -z 2>/dev/null)

    if [[ -n $branch ]]; then
        if [[ $branch == '(detached)' ]]; then branch="HEAD@${oid:0:8}"; fi
        if (( staged || modified || untracked || conflicts )); then color=$__supermux_color_git_dirty; fi
        if (( conflicts )); then color=$__supermux_color_git_conflict; fi
        if [[ $ahead != +0 ]]; then markers+=" ↑${ahead#+}"; fi
        if [[ $behind != -0 ]]; then markers+=" ↓${behind#-}"; fi
        if (( staged )); then markers+=" +$staged"; fi
        if (( modified )); then markers+=" ~$modified"; fi
        if (( untracked )); then markers+=" ?$untracked"; fi
        if (( conflicts )); then markers+=" !$conflicts"; fi
        if [[ $stashed != 0 ]]; then markers+=" *$stashed"; fi
        __supermux_prompt_git="${branch//[[:cntrl:]]/?}$markers"
        __supermux_prompt_segment "$color" ' ${__supermux_prompt_git}'
    fi
    # Ctrl-C conventionally returns 130. Keep $? intact and omit its badge.
    if (( __supermux_prompt_status != 0 && __supermux_prompt_status != 130 )); then
        __supermux_prompt_segment "$__supermux_color_failure" 'exit ${__supermux_prompt_status}'
    fi
    PS1+="\\[\\e[0;38;${previous_color}m\\]"
    PS1+='\[\e[0m\] \$ '
    return "$__supermux_prompt_status"
}

shopt -s promptvars
PROMPT_COMMAND=(__supermux_capture_prompt_status "${PROMPT_COMMAND[@]}" __supermux_render_prompt)

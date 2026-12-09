# Bash reads this file for interactive panes started with dmux --prompt.
if [[ -r ~/.bashrc ]]; then
    source ~/.bashrc
fi

__dmux_capture_prompt_status() {
    __dmux_prompt_status=$?
    return "$__dmux_prompt_status"
}

__dmux_render_prompt() {
    local record branch='' oid='' ahead=+0 behind=-0 stashed=0
    local staged=0 modified=0 untracked=0 conflicts=0 markers='' color=92

    __dmux_prompt_cwd=$PWD
    if [[ -n ${HOME:-} ]]; then
        if [[ $PWD == "$HOME" ]]; then
            __dmux_prompt_cwd='~'
        elif [[ $PWD == "${HOME%/}/"* ]]; then
            __dmux_prompt_cwd="~${PWD#"${HOME%/}"}"
        fi
    fi
    __dmux_prompt_cwd=${__dmux_prompt_cwd//[[:cntrl:]]/?}

    # Keep path and ref names in variables so Bash won't parse them as prompt code.
    PS1='\[\e[90m\]\u@\h\[\e[0m\] \[\e[96m\]${__dmux_prompt_cwd}\[\e[0m\]'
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
        if (( staged || modified || untracked || conflicts )); then color=93; fi
        if (( conflicts )); then color=91; fi
        if [[ $ahead != +0 ]]; then markers+=" ↑${ahead#+}"; fi
        if [[ $behind != -0 ]]; then markers+=" ↓${behind#-}"; fi
        if (( staged )); then markers+=" +$staged"; fi
        if (( modified )); then markers+=" ~$modified"; fi
        if (( untracked )); then markers+=" ?$untracked"; fi
        if (( conflicts )); then markers+=" !$conflicts"; fi
        if [[ $stashed != 0 ]]; then markers+=" *$stashed"; fi
        __dmux_prompt_git="[${branch//[[:cntrl:]]/?}$markers]"
        PS1+=' \[\e['"$color"'m\]${__dmux_prompt_git}\[\e[0m\]'
    fi
    if (( __dmux_prompt_status )); then
        PS1+=' \[\e[91m\]exit ${__dmux_prompt_status}\[\e[0m\]'
    fi
    PS1+=' \$ '
    return "$__dmux_prompt_status"
}

shopt -s promptvars
PROMPT_COMMAND=(__dmux_capture_prompt_status "${PROMPT_COMMAND[@]}" __dmux_render_prompt)

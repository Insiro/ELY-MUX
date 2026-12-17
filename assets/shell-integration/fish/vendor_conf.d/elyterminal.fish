# ELYTerminal: restore XDG_DATA_DIRS, report the folder, mark what this fish leaves unmarked; fish_title keeps the title.
if test -n "$ELY_FISH_XDG_DATA_DIRS"
    set -gx XDG_DATA_DIRS $ELY_FISH_XDG_DATA_DIRS
else
    set -e XDG_DATA_DIRS
end
set -e ELY_FISH_XDG_DATA_DIRS
# A Claude tab's id and prelude stay the shell's own, for its first prompt.
set -g _ely_cl_ask "$ELY_CLAUDE"
set -g _ely_cl_pre "$ELY_CLAUDE_PRELUDE"
set -e ELY_CLAUDE
set -e ELY_CLAUDE_PRELUDE
if set -q ELY_CYGPATH
    set -g _ely_cygpath $ELY_CYGPATH
    set -e ELY_CYGPATH
end
if status is-interactive
    # Claude's line, put on the first prompt's command line and run; no eval of its id.
    if test -n "$_ely_cl_ask"
        function _ely_claude --on-event fish_prompt
            functions -e _ely_claude
            set -l word
            set -l re '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
            switch "$_ely_cl_ask"
                case 'new:*'
                    set word 'claude --session-id'
                case 'resume:*'
                    set word 'claude --resume'
                case 'codex:*'
                    set word 'codex -c tui.resume_cwd=current resume'
                case 'codex-new:*'
                    # A fresh Codex names its own id.
                    set word codex
                    set re '^$'
            end
            set -l id (string replace -r '^[^:]*:' '' -- "$_ely_cl_ask")
            set -l line (string trim -r -- "$word $id")
            test -n "$_ely_cl_pre"; and set line "$_ely_cl_pre"\n"$line"
            set -e _ely_cl_ask
            set -e _ely_cl_pre
            # A bare D before the prompt tells the terminal Claude does not start.
            if test -z "$word"; or not string match -qr $re -- "$id"
                echo 'ELYTerminal: ELY_CLAUDE names no Claude session, so claude does not start' >&2
                printf '\e]133;D;aid=elyterminal\a'
                return
            end
            set -g _ely_cl_line $line
            # The terminal sends this key once the prompt reads: fish holds keys while it waits on its own questions to the terminal, where a line run at once aborted fish.
            function _ely_claude_go
                bind -e \ue000
                bind -M insert -e \ue000
                functions -e _ely_claude_go
                commandline -r -- $_ely_cl_line
                set -g _ely_cl_ran $_ely_cl_line
                set -e _ely_cl_line
                commandline -f execute
            end
            bind \ue000 _ely_claude_go
            bind -M insert \ue000 _ely_claude_go
            # Claude's command starts right after a prompt start of its own, which tells it from a line typed ahead.
            function _ely_claude_mark --on-event fish_preexec
                set -q _ely_cl_ran; and test "$argv" = "$_ely_cl_ran"; or return
                functions -e _ely_claude_mark
                set -e _ely_cl_ran
                # fish marked the start already: once more after it.
                printf '\e]133;A;aid=elyterminal\a\e]133;C;aid=elyterminal\a'
            end
        end
    end
    function _ely_prompt --on-event fish_prompt
        set -l dir $PWD
        if set -q _ely_cygpath
            # Under MSYS2 the folder goes as Windows names it; cygpath runs once per folder.
            if test "$PWD" != "$_ely_cyg_pwd"
                set -g _ely_cyg_pwd $PWD
                set -g _ely_cyg_dir ($_ely_cygpath -m -- $PWD 2>/dev/null | string collect)
                if string match -qr '^[A-Za-z]:' -- $_ely_cyg_dir
                    set _ely_cyg_dir /$_ely_cyg_dir
                else if not string match -qr '^//' -- $_ely_cyg_dir
                    set _ely_cyg_dir
                end
            end
            set dir $_ely_cyg_dir
        else if set -q ELY_WSL
            # Under WSL the folder goes as Windows names it: a drive's, or the distribution's share.
            set dir (wslpath -w $PWD 2>/dev/null | string replace -a '\\' / | string collect)
            if string match -qr '^[A-Za-z]:' -- $dir
                set dir /$dir
            else if not string match -qr '^//' -- $dir
                set dir
            end
        end
        test -n "$dir"; and printf '\e]7;file://%s\a' (string escape --style=url -- $dir)
    end
    # fish 4.3 marks its own prompts and commands; 4.0 all but the prompt's end; older ones none.
    set -l v (string split ' ' -- (string replace -r '^(\d+)\.(\d+).*' '$1 $2' -- $version))
    if test $v[1] -lt 4
        set -g _ely_marks A B
        function _ely_preexec --on-event fish_preexec
            printf '\e]133;C;aid=elyterminal\a'
        end
        function _ely_postexec --on-event fish_postexec
            printf '\e]133;D;%s;aid=elyterminal\a' $status
        end
    else if test $v[1] -eq 4 -a $v[2] -lt 3
        set -g _ely_marks B
    end
    if set -q _ely_marks
        # The user's prompt loads late and may change; the marks go around the one shown.
        function _ely_wrap --on-event fish_prompt
            if functions -q _ely_user_prompt; and string match -q '*_ely_user_prompt*' -- (functions fish_prompt)
                return
            end
            functions -q _ely_user_prompt; and functions -e _ely_user_prompt
            functions -c fish_prompt _ely_user_prompt
            function fish_prompt
                # First, so the user's prompt sees the command's status.
                set -l text (_ely_user_prompt | string collect -N)
                contains A $_ely_marks; and printf '\e]133;A;aid=elyterminal\a'
                printf '%s\e]133;B\a' "$text"
            end
        end
    end
end

package cli

import "github.com/zm2231/agenthail/internal/surface"

const (
	keyFlags           = "--key-file= --key-env= --keychain-service= --keychain-account= --key-command "
	ledgerWriteFlags   = " --project= --from= --json --help"
	ledgerReadFlags    = " --project= --json --help"
	ledgerHandoffFlags = " --done=* --remaining=* --decisions=* --uncertain=*"
	workFilters        = "--state= --type= --priority= --label=* --assignee= --mine --clause= --found --parent= --sort= --limit= --all" + ledgerWriteFlags
)

var ledgerWork = func() *command {
	reasonOnly := cmd("--reason=" + ledgerWriteFlags)
	list := cmd(workFilters)
	show := cmd(ledgerReadFlags)
	add := cmd("--clause=* --found-in= --parent= --type= --priority= --description= --acceptance= --label=* --confirm-new" + ledgerWriteFlags)
	edit := cmd("--text= --type= --priority= --description= --acceptance= --label=* --unlabel=* --parent= --no-parent" + ledgerWriteFlags)
	submit := cmd("--changed= --see= --checked= --reason=" + ledgerWriteFlags)
	return cmd(workFilters, subcommands{
		"list": list, "search": list,
		"show":  show,
		"tree":  cmd("--all" + ledgerReadFlags),
		"ready": show, "next": show, "critical-path": show,
		"add": add, "create": add, "new": add,
		"edit": edit, "update": edit,
		"link":    reasonOnly,
		"comment": cmd(ledgerWriteFlags),
		"log":     cmd("--type=" + ledgerWriteFlags),
		"verify":  cmd(ledgerWriteFlags),
		"claim":   reasonOnly, "start": reasonOnly,
		"block": reasonOnly, "unblock": reasonOnly, "release": reasonOnly,
		"reopen": reasonOnly, "restore": reasonOnly, "delete": reasonOnly, "close": reasonOnly,
		"submit": submit, "review": submit,
		"brief":       cmd("--changed= --see= --checked= --as-lead" + ledgerWriteFlags),
		"scope":       cmd("--section=* --assumption=* --kill=* --drop=* --as-lead" + ledgerWriteFlags),
		"procedure":   cmd("--type= --section=* --as-lead" + ledgerWriteFlags),
		"approve":     cmd("--utterance= --as-lead --submit=* --reason=" + ledgerWriteFlags),
		"reject":      cmd("--reason= --utterance= --as-lead --submit=*" + ledgerWriteFlags),
		"review-pass": reasonOnly,
		"takeover":    cmd("--then= --force --reason= --utterance=" + ledgerWriteFlags),
		"dep":         cmd("--on= --remove" + ledgerWriteFlags),
		"undep":       cmd("--on=" + ledgerWriteFlags),
		"handoff":     cmd("--reason=" + ledgerHandoffFlags + ledgerWriteFlags),
		"park":        cmd("--usage= --later= --person= --ask= --idea --utterance= --goal= --plan= --first-test= --why= --until= --for-session= --reason=" + ledgerHandoffFlags + ledgerWriteFlags),
		"unpark":      reasonOnly,
	})
}()

var ledgerCommand = func() *command {
	status := cmd("--from=" + ledgerReadFlags)
	attach := cmd("--as= --to= --clause=* --type= --source= --adopt --reject --ack --session= --covers=* --goal= --plan= --first-test= --expected= --reading=* --and" + ledgerWriteFlags)
	attach.separator = "--and"
	subs := subcommands{
		"work":         ledgerWork,
		"asks":         cmd("--json --help"),
		"ask":          cmd("--json --help"),
		"show":         cmd(ledgerReadFlags),
		"words":        cmd("--context= --json --help"),
		"goals":        cmd("--json --help"),
		"questions":    cmd("--all --json --help"),
		"goal":         cmd(ledgerWriteFlags),
		"attach":       attach,
		"propose":      cmd("--as= --to= --clause=* --type=" + ledgerWriteFlags),
		"question":     cmd("--to= --recommendation= --default= --deadline= --kind= --keeps-breadth" + ledgerWriteFlags),
		"own":          cmd("--session=" + ledgerWriteFlags),
		"progress":     cmd("--ref=" + ledgerWriteFlags),
		"wait":         cmd("--condition= --deadline=" + ledgerWriteFlags),
		"check":        cmd(ledgerWriteFlags),
		"check-report": cmd("--none --missing=* --in=* --json --help"),
		"enable":       cmd("--attach= --json --help"),
		"disable":      cmd("--json --help"),
		"status":       status, "current": status,
		"backlog": cmd("--kind= --ready --triage --days= --limit=" + ledgerReadFlags),
		"import":  cmd("--help", subcommands{"td": cmd("--all --dry-run --fix-parents" + ledgerWriteFlags)}),
		"owner":   cmd("--accept" + ledgerReadFlags),
		"digest":  cmd("--through=" + ledgerReadFlags),
		"phases":  cmd("--label=*" + ledgerWriteFlags),
		"proof":   cmd("--title= --expected= --observed= --outcome= --revision= --link=* --operation= --step= --base= --remove --as-lead" + ledgerWriteFlags),
	}
	for word := range ledgerWorkShortForms {
		subs[word] = ledgerWork.subs[word]
	}
	return cmd("--all --provisional --json --help", subs).takingDashedValues()
}()

var commandTree = func() map[string]*command {
	readPage := "--before= --timeout= --max-bytes= --report --json"
	turnControl := cmd("--timeout= --json")
	threadLifecycle := cmd("--timeout= --json --help")
	threadMark := cmd("--json --help")
	threadSubs := subcommands{
		"create": cmd("--message= --cwd= --alias= --model= --approval= --effort= --mode= --service-tier= --output-schema= --name= --worktree --branch= --base= --agent= --permission-mode= --root= --host= --from= --task --item= --timeout= --json --help"),
		"fork":   cmd("--model= --last-turn= --alias= --from= --timeout= --json --help"),
		"status": threadLifecycle, "stop": threadLifecycle, "resume": threadLifecycle, "logs": threadLifecycle,
		"settings": threadMark,
		"account":  threadMark,
		"snooze":   cmd("--until= --until-finished --json --help"),
		"wake":     threadMark,
		"adopt":    cmd("--wait= --timeout= --stop-terminal --json --help"),
		"clean":    cmd("--remove-ignored=* --json --help"),
		"queue":    cmd("--id= --ids= --client-id= --cursor= --timeout= --json --help"),
	}
	for mark := range threadMarks {
		threadSubs[mark] = threadMark
	}
	goalAction := cmd("")
	goal := cmd("--json", subcommands{"set": goalAction, "edit": goalAction, "pause": goalAction, "resume": goalAction, "budget": goalAction, "clear": goalAction})
	goal.subAt = 1
	queueRemove := cmd("")
	prOperation := cmd("--repo= --item= --project= --session= --json")
	rolesRead := cmd("--json")
	rolesAssign := cmd("--session= --identity= --alias=")
	rolesChange := cmd("")
	proxiesKey := cmd(keyFlags)
	proxiesRemove := cmd("")
	hostsList := cmd("--json --help")
	hostsOnly := cmd("--help")
	devicesList := cmd("--json --help")
	projectList := cmd("--all --json --help")
	projectChange := cmd("--json --help")
	signinList := cmd("--json --help")
	signinOnly := cmd("--help")
	agentsList := cmd("--json --help")
	identityJSON := cmd("--json")
	identity := cmd("--json", subcommands{
		"list": identityJSON, "ls": identityJSON, "add": identityJSON, "rm": identityJSON, "remove": identityJSON,
		"remote": cmd("--access-client-id= --access-email= --rotate --off --json"),
		"access": cmd("--json", subcommands{"set": cmd("--team= --aud= --json"), "clear": identityJSON}),
		"set":    cmd("--send-mode= --json"),
	})
	channelRemove := cmd("--all")
	channelSend := cmd("--from= --json")
	relayRemove := cmd("")
	triggersJSON := cmd("--json")
	extensionsJSON := cmd("--json")
	uiPlain := cmd("")
	uiMessage := cmd("--message=")
	dashboardRemoteOn := "--tailscale= --json --no-open"
	dashboardRemoteState := cmd("--tailscale= --json")
	dashboardRemote := cmd(dashboardRemoteOn, subcommands{"on": cmd(dashboardRemoteOn), "status": dashboardRemoteState, "off": dashboardRemoteState})
	version := cmd("--json")
	update := cmd("--check --json --help")
	help := cmd("")
	list := cmd("--all --archived --recent --running --cwd= --project= --wide --json")
	projectWorktreeSetting := cmd("--clear --json --help")
	project := cmd("--help", subcommands{
		"list": projectList, "ls": projectList,
		"add":    cmd("--name= --host= --join= --json --help"),
		"unjoin": cmd("--host= --json --help"),
		"remove": projectChange, "rm": projectChange, "rename": projectChange, "archive": projectChange, "unarchive": projectChange,
		"link": projectChange, "unlink": projectChange, "mcp": projectChange,
		"rules":         cmd("--file= --clear --json --help"),
		"worktree-base": projectWorktreeSetting, "worktree-prefix": projectWorktreeSetting,
		"account": cmd("--clear --proxy= --json --help"),
	})
	lastPage := cmd(readPage + " --full")
	return map[string]*command{
		"list": list, "ls": list,
		"runs":   cmd("--json"),
		"whoami": cmd("--json"),
		"roots":  cmd("--json", subcommands{"default": cmd("--json")}),
		"usage":  cmd("--json"),
		"proxies": cmd("--json", subcommands{
			"add": proxiesKey, "key": proxiesKey, "rm": proxiesRemove, "remove": proxiesRemove,
			"prefer": cmd("--only --now --yes --json"),
		}),
		"claude": cmd("", subcommands{"settings": cmd("", subcommands{
			"compact": cmd("--root= --model= --enabled= --idle= --agenthail-idle= --agenthail-idle-min= --agenthail-prelimit= --json"),
		})}),
		"search": cmd("", subcommands{"codex": cmd("--json")}),
		"send":   cmd(flagsOf(surface.SendValueFlags, surface.SendBoolFlags)),
		"reply":  cmd(readPage),
		"last":   lastPage, "tail": lastPage,
		"stream":          cmd("--timeout="),
		"goal":            goal,
		"compact":         cmd(""),
		"model":           turnControl,
		"permission-mode": turnControl,
		"requests":        turnControl,
		"answer":          cmd("--request= --reason= --answers= --minutes= --until= --timeout= --json"),
		"signal":          cmd("--project= --timeout= --json"),
		"wakeup":          cmd("--at= --in= --timeout= --json --help", subcommands{"list": cmd("--timeout= --json"), "cancel": cmd("--timeout= --json")}),
		"ask": cmd("--question=* --multi* --option=* --recommend=* --link=* --item= --default= --default-after= --json --help", subcommands{
			"list": cmd("--json"), "show": cmd("--json"), "answer": cmd(""), "escalate": cmd(""), "withdraw": cmd(""),
		}),
		"brief":     cmd("--from= --json --help"),
		"control":   turnControl,
		"interrupt": turnControl,
		"steer":     turnControl,
		"queue": cmd("", subcommands{
			"list": cmd("--target= --cwd= --project= --all --mine --json --help"),
			"rm":   queueRemove, "cancel": queueRemove, "clear": queueRemove,
		}),
		"roles": cmd("--json", subcommands{
			"list": rolesRead, "show": rolesRead, "explain": rolesRead,
			"assign": rolesAssign, "unassign": rolesAssign,
			"create": rolesChange, "delete": rolesChange, "reset": rolesChange, "set": rolesChange,
			"reach": rolesChange, "limit": rolesChange, "tools": rolesChange, "ledgers": rolesChange,
		}),
		"history": cmd("--json"),
		"thread":  cmd("--help", threadSubs),
		"run":     cmd("--name= --until= --wait --output=* --json --help", subcommands{"stop": cmd("--json --help"), "list": cmd("--json --help"), "compose": verbatimCommand()}),
		"pr":      cmd("", subcommands{"link": prOperation, "unlink": prOperation, "watch": prOperation, "unwatch": prOperation}),
		"hosts": cmd("--json --help", subcommands{
			"list": hostsList, "ls": hostsList,
			"invite": hostsOnly, "remove": hostsOnly, "rm": hostsOnly, "name": hostsOnly,
			"add":        cmd("--address= --name= --help"),
			"rotate-key": cmd("--revoke --help"),
		}),
		"move": cmd("--to= --root= --wait= --timeout= --stop-terminal --json --help", subcommands{
			"list": cmd("--unfinished --timeout= --json --help"),
		}),
		"devices": cmd("--json --help", subcommands{
			"list": devicesList, "ls": devicesList,
			"pair":   cmd("--name= --json --help"),
			"remove": cmd("--help"), "rm": cmd("--help"),
		}),
		"project": project, "projects": project,
		"signin": cmd("--json --help", subcommands{
			"list": signinList, "ls": signinList,
			"add": cmd("--label= --help"),
			"use": signinOnly, "rm": signinOnly, "remove": signinOnly,
		}),
		"agents":     cmd("--json --help", subcommands{"list": agentsList, "ls": agentsList, "use": cmd("--help")}),
		"identify":   cmd(""),
		"identity":   identity,
		"identities": identity,
		"inbox":      cmd("--all --peek --limit= --wait= --prune= --json"),
		"coordinator": cmd("--cwd= --json", subcommands{
			"list":  cmd("--json"),
			"set":   cmd("--name= --instructions= --permission-mode= --replace --json"),
			"new":   cmd("--name= --instructions= --permission-mode= --replace --model= --cwd= --host= --json"),
			"clear": cmd("--cwd= --name= --json"),
		}),
		"channel": cmd("", subcommands{
			"create": cmd(""), "add": cmd(""), "rename": cmd(""),
			"rm": channelRemove, "remove": channelRemove,
			"list": cmd("--json"),
			"send": channelSend, "broadcast": channelSend,
		}),
		"relay": cmd("", subcommands{
			"add":   cmd("--once --when="),
			"list":  cmd("--json"),
			"edit":  cmd("--to= --pattern= --once --persistent --when="),
			"pause": relayRemove, "resume": relayRemove, "rm": relayRemove, "remove": relayRemove, "delete": relayRemove,
		}),
		"daemon":     cmd(""),
		"daemon-run": cmd(""),
		"debug":      cmd(""),
		"mcp":        cmd(""),
		"launch":     cmd(""),
		"doctor":     cmd("--json"),
		"registry":   cmd(""),
		"hook": cmd("", subcommands{
			"session-context":    cmd("--surface= --claude-pid="),
			"subagent":           cmd("--host"),
			"ask":                cmd(""),
			"permission-request": cmd(""),
			"stop":               cmd("--surface= --terminal"),
		}),
		"hooks": cmd("", subcommands{
			"install":   cmd("--remote-control=", subcommands{"codex": cmd("")}),
			"uninstall": cmd(""),
			"status":    cmd(""),
		}),
		"triggers": cmd("--json", subcommands{
			"status": triggersJSON, "test": triggersJSON, "retry": triggersJSON, "reload": triggersJSON,
			"runs": cmd("--trigger= --session= --limit= --json"),
		}),
		"extensions": cmd("--json", subcommands{
			"list": extensionsJSON, "run": extensionsJSON, "approve": extensionsJSON, "reload": extensionsJSON,
			"history": extensionsJSON, "undo": extensionsJSON,
			"build": cmd("--agent= --json"),
			"call":  cmd("--input= --json"),
			"key":   cmd(keyFlags + "--clear --json"),
		}),
		"plugins": cmd("--json", subcommands{
			"list": cmd("--json"), "allow": cmd("--project= --json"), "disallow": cmd("--project= --json"),
			"on": cmd("--project= --json"), "off": cmd("--project= --json"),
		}),
		"permissions": cmd("--json", subcommands{"request": cmd("")}),
		"person":      cmd("", subcommands{"name": cmd("--reset --json")}),
		"ledger":      ledgerCommand,
		"ui": cmd("--help", subcommands{
			"get": cmd("--resolved --device= --name= --json"),
			"set": uiMessage, "unset": uiMessage, "write": uiMessage,
			"check": uiPlain, "diff": uiPlain, "undo": uiPlain, "path": uiPlain, "help": uiPlain,
			"log":           cmd("--limit= --json"),
			"show-defaults": cmd("--docs"),
		}),
		"dashboard": cmd("", subcommands{
			"open":    cmd(""),
			"enable":  cmd("--no-open"),
			"disable": cmd(""),
			"status":  cmd(""),
			"config":  cmd("--codex-recent-hours="),
			"remote":  dashboardRemote,
			"token":   cmd("", subcommands{"rotate": cmd("")}),
		}),
		"version": version, "--version": version,
		"update": update, "upgrade": update,
		"codex":         verbatimCommand(),
		"launcher-exec": cmd(""),
		"help":          help, "-h": help, "--help": help,
	}
}()

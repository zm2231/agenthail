package agenttools

// ServerInstructions is the agenthail MCP server's initialize instructions.
// Codex lists a deferred tool namespace by the first line of its server's
// instructions, cut at 250 characters, so that line alone must say what the
// tools are for.
const ServerInstructions = "Agenthail connects you to the person and to other agent sessions: put a decision to the person or your lead (" + Ask + "), message a session (agenthail_send), and find and log project work (agenthail_ledger_read, agenthail_ledger_write).\n" +
	"agenthail_whoami says who you are, which project you are in and who you report to. When an agent started you, report to it with agenthail_send.\n" +
	"Your Agenthail tool definitions are the ones this session started with, and Agenthail may have been updated since. If someone names a field your definition lacks, send it anyway: Agenthail refuses a field it does not take and says what it takes."

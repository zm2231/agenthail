package daemon

import (
	"time"

	"github.com/zm2231/agenthail/internal/delivery"
	"github.com/zm2231/agenthail/internal/registry"
	"github.com/zm2231/agenthail/internal/surface"
)

func (d *Daemon) markChatReply(sessionID string) registry.ChatReplyMark {
	mark, err := d.Registry.MarkChatReply(sessionID)
	if err != nil {
		d.log.Printf("mark the asks open before the person's reply: %s", err)
	}
	return mark
}

func (d *Daemon) linkChatReply(p principal, session *surface.Session, author surface.Author, mark registry.ChatReplyMark, message string, receipt *delivery.Receipt) {
	if receipt == nil || author != surface.AuthorPerson || !p.forThePerson() {
		return
	}
	linked, err := d.Registry.LinkChatReply(session.ID, receipt.DeliveryID, mark, message)
	if err != nil {
		d.log.Printf("link the person's reply to %s's asks: %s", d.resolveDisplay(session.ID), err)
		return
	}
	if linked > 0 {
		d.answerAsksInChat()
	}
}

func (d *Daemon) answerAsksInChat() {
	answered, err := d.Registry.AnswerAsksInChat(time.Now())
	if err != nil {
		d.log.Printf("close the asks answered in chat: %s", err)
	}
	if len(answered) == 0 {
		return
	}
	for _, closed := range answered {
		entry := registry.HistoryEntry{Kind: "request-answered", SessionID: closed.Ask.SessionID, Message: closed.Ask.ID, Result: "answered in chat by message " + closed.MessageID}
		if err := d.Registry.RecordHistory(entry); err != nil {
			d.log.Printf("record the chat answer to %s: %s", closed.Ask.ID, err)
		}
		d.publishAsk(closed.Ask.SessionID)
	}
	d.sendWithdraws()
	d.decisions.poke()
}

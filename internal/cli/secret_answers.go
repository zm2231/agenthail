package cli

import (
	"bufio"
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"

	"golang.org/x/term"

	"github.com/zm2231/agenthail/internal/surface"
)

func secretQuestions(request surface.Request) []surface.Question {
	var secret []surface.Question
	for _, question := range request.Questions {
		if question.Secret != nil && *question.Secret {
			secret = append(secret, question)
		}
	}
	return secret
}

// An answer typed as an argument stays in the shell's history and shows in the
// process list, so a secret one is taken only from a hidden prompt or stdin.
func addSecretAnswers(request surface.Request, decision *surface.Response) error {
	secret := secretQuestions(request)
	if len(secret) == 0 || len(decision.Choices) > 0 {
		return nil
	}
	for _, question := range secret {
		if _, typed := decision.Answers[question.Question]; typed {
			return fmt.Errorf("request %s asks for a secret answer: leave it out of the command, which your shell keeps, and type it when asked or pipe it in, one line per secret question", request.ID)
		}
	}
	if decision.Answers == nil {
		decision.Answers = map[string]string{}
	}
	stdin := bufio.NewReader(os.Stdin)
	terminal := term.IsTerminal(int(os.Stdin.Fd()))
	for _, question := range secret {
		answer, err := readSecret(stdin, terminal, question)
		if err != nil {
			return fmt.Errorf("request %s: %w", request.ID, err)
		}
		decision.Answers[question.Question] = answer
	}
	return nil
}

func readSecret(stdin *bufio.Reader, terminal bool, question surface.Question) (string, error) {
	var line string
	if terminal {
		fmt.Fprintf(os.Stderr, "%s\nAnswer (hidden): ", question.Question)
		typed, err := term.ReadPassword(int(os.Stdin.Fd()))
		fmt.Fprintln(os.Stderr)
		if err != nil {
			return "", err
		}
		line = string(typed)
	} else {
		line, _ = stdin.ReadString('\n')
	}
	line = strings.TrimRight(line, "\r\n")
	if strings.TrimSpace(line) == "" {
		return "", errors.New("no answer to " + strconv.Quote(question.Question) + " was given")
	}
	return line, nil
}

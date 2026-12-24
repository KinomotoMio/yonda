# Yonda's vision

*The story keeps writing itself. Come back for the next line.*

You ask a coding agent to make a sidebar feel lighter and step away. By the
time you pick up another Mac, the change is ready. You try the sidebar in
your browser, open the agent's window and type, “Keep the way it opens.
Make it close a little faster.”

The name Yonda plays on two Japanese expressions. *Yonda?* can mean
“Did you call me?” and *yonda* can mean “I read it.” In this story, both
lines belong to you. You step away as the author of a request. When the
work needs your judgment, you come back as the first reader of the result.
Trying what the agent built tells you what to write next.

You should not have to keep checking whether it is time to come back. The agent knows when
it needs you: for a decision, for something only you know, for your hands, or to try what it
made. **The agent calls, and answering the call puts you in front of what it is about.**

## The moment that matters

A message saying “done” cannot tell you whether the sidebar feels right.
Trying it takes a few seconds. Finding the right machine, build, browser
tab and conversation can take much longer.

**Make it as easy to try the result as it was to ask for the change.**
Keep the project, tools and running work where they are. Bring just enough
of that work to the developer to make the next decision.

## How we choose what to build

- **Go straight to the result.** Start with the developer's existing SSH
  setup. For a web app, bring the live page into a local browser. For a
  native app, bring the relevant window. A server can have something worth
  trying even when it has no desktop.
- **Call when the person is needed.** A call is made because an agent cannot settle
  something without them, whether or not there is anything to look at. A page, a choice or
  a place in the page is something it may bring along. One thing is asked at a time. What the
  person says goes back to the agent in a form it can act on, “not now” is an answer they can
  give, and silence is never taken for a yes. An agent is reminded that it can call only while
  they are connected from another device: whoever sits still is not taken to have left.
- **Keep the work running.** Leaving a view should leave the build, the
  conversation and the application running. If the target has changed,
  say so before showing a different result.
- **Let people and tools inspect the same work.** A developer using the
  app and an agent using the CLI should be able to identify the same run
  and tell what evidence is missing. Asking an agent to investigate a
  failure should work even when the developer has no viewer open.
- **Leave the decision with the developer.** Finding a window can take
  just an identifier. Investigating a visual glitch may take a few frames.
  Let the developer choose what to share, for how long, and whether anyone
  else may act on it.

For each proposal, ask what the agent needs of the developer, what they
have before them when they come back, and which decision that will help them make.

See the [README](../README.md) for what works today and
[applications across platforms](platforms.md) for how the design supports
those choices.

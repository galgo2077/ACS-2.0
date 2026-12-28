# Proposed authoring source for the settings exported at packaging time.
# This data does not install a service or evaluate a checkout on startup.
{
  schemaVersion = 1;
  session = {
    agentCount = 1;
    serverScope = "account-profile";
    sharedTransport = "private-local";
    accountChoice = "per-session";
  };
  resume = {
    requireConfirmedReset = true;
    reopenArmedTerminal = true;
    terminal = "system-default-only";
    reconcileBeforeContinue = true;
    stopOnCancel = true;
  };
  context = {
    selection = "on-demand";
    conversation = "brief-natural";
    noteMode = "compact";
    hotSummaryBytes = 1024;
  };
  memory = {
    shareWithin = "account-project";
    privateTaskNotes = true;
    backend = "local-notes";
  };
  tools = {
    discovery = "on-gap";
    cliGeneration = "isolated";
    activateUnverified = false;
  };
}

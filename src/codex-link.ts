// POSIX single-quote both paths. Codex receives a link path, never the session key.
export function codexRegistration(executable: string, link: string) {
  if ([executable, link].some(value => !value.startsWith("/") || /[\x00-\x1f\x7f]/u.test(value))) {
    return null;
  }
  const quote = (value: string) => "'" + value.replaceAll("'", "'\\''") + "'";
  return "codex mcp add malimana -- " + quote(executable) + " --mcp-link " + quote(link);
}

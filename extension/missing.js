// Shows the command that installs the helper on this system, and copies it.
"use strict";

const RELEASE = "https://github.com/Oneiros90/farscreen/releases/latest/download/farscreen";
const command = navigator.platform.startsWith("Win")
  // Without variables, which PowerShell and the old prompt would read differently.
  ? `powershell -c "cd ([IO.Path]::GetTempPath()); irm ${RELEASE}-Windows-x86_64.exe -OutFile farscreen.exe; .\\farscreen.exe install"`
  : `curl -fsSLo /tmp/farscreen ${RELEASE}-$(uname -s)-$(uname -m) && chmod +x /tmp/farscreen && /tmp/farscreen install`;

document.querySelector("code").textContent = command;
document.querySelector("button").addEventListener("click", async () => {
  await navigator.clipboard.writeText(command);
  document.querySelector("small").textContent = browser.i18n.getMessage("copied");
});

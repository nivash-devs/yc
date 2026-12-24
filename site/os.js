// Runs before the page is drawn, so the right button and keys are there from the start
const agent = navigator.userAgent
const touchMac = agent.includes("Mac") && navigator.maxTouchPoints > 1
document.documentElement.dataset.os = /Android|iPhone|iPad|Mobile/.test(agent) || touchMac
  ? "phone"
  : agent.includes("Windows")
    ? "windows"
    : agent.includes("Mac")
      ? "mac"
      : "other"

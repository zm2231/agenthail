(() => {
  const PLACEHOLDER = "agenthail-key";
  const setValue = (input, value) => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set.call(input, value);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const attempt = () => {
    const input = document.querySelector('input[type="password"]');
    if (!input || input.dataset.forgeSignin) return false;
    input.dataset.forgeSignin = "1";
    setValue(input, PLACEHOLDER);
    const remember = input.form?.querySelector('input[type="checkbox"]') ?? document.querySelector('input[type="checkbox"]');
    if (remember && !remember.checked) remember.click();
    if (input.form) input.form.requestSubmit();
    else input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true }));
    return true;
  };
  const start = () => {
    if (attempt()) return;
    const observer = new MutationObserver(() => attempt() && observer.disconnect());
    observer.observe(document.documentElement, { childList: true, subtree: true });
    setTimeout(() => observer.disconnect(), 15000);
  };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();

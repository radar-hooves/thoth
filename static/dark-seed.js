// The window's theme decides, before first paint. Same-origin and render-blocking
// so the CSP needs no inline allowance.
if (matchMedia('(prefers-color-scheme: dark)').matches) {
	document.documentElement.classList.add('dark');
}

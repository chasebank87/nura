/** The sections of the app, in the order of the menu. */
export const places = [
  ["Today", "/"], ["Customers", "/customers"], ["Policies", "/policies"], ["Plans", "/plans"], ["Activities", "/activities"],
  ["Tasks", "/tasks"], ["Events", "/events"], ["Insights", "/insights"], ["Documents", "/documents"], ["Reports", "/reports"], ["Settings", "/settings"],
] as const;

/** The section an address is in. `name` is Today for an address that belongs to none. */
export function sectionOf(path: string): { name: string; to: string; known: boolean } {
  const found = places.find(([, to]) => to !== "/" && (path === to || path.startsWith(`${to}/`)));
  const [name, to] = found ?? places[0];
  return { name, to, known: !!found || path === "/" };
}

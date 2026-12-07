declare global {
  namespace App {
    interface PageState {
      /** Customers that a list passes to the page for group tasks. */
      customers?: string[];
      /** Plans that the plans list passes to Copy to a new year, all from one plan year. */
      plans?: { ids: string[]; year: number | null };
    }
  }
}

export {};

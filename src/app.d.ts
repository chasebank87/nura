declare global {
  namespace App {
    interface PageState {
      /** Customers that a list passes to the page for group tasks. */
      customers?: string[];
    }
  }
}

export {};

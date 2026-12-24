/** A reason to change nothing, with the untrusted text that goes with it. */
export class Refusal extends Error {
  detail?: string;
  constructor(message: string, detail?: string) {
    super(message);
    this.detail = detail;
  }
}

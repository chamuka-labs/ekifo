/** The offsets of the pages before this one. Pages differ in length, so they cannot be computed. */
export class Trail {
  private readonly before: number[] = [];
  offset = 0;

  next(offset: number): void {
    this.before.push(this.offset);
    this.offset = offset;
  }

  back(): void {
    this.offset = this.before.pop() ?? 0;
  }
}

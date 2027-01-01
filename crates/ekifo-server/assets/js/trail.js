export class Trail {
    before = [];
    offset = 0;
    next(offset) {
        this.before.push(this.offset);
        this.offset = offset;
    }
    back() {
        this.offset = this.before.pop() ?? 0;
    }
}

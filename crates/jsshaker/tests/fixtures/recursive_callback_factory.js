class Menu {
  open() { bind(() => this.close(), () => changed() && this.close(), () => this.refresh()); }
  close() { bind(() => this.refresh(), () => changed() && this.refresh(), () => this.open()); }
  refresh() { bind(() => this.open(), () => changed() && this.open(), () => this.close()); }
  unused() { fail(); }
}
mount(() => new Menu().open());

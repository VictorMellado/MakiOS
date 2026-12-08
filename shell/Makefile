# maki-shell: ventana de escritorio de MakiOS (WebKitGTK 4.1).
PREFIX ?= /usr
PKGS = webkit2gtk-4.1 gtk+-3.0
CFLAGS ?= -O2
CFLAGS += -std=c11 -Wall -Wextra -Werror=implicit-function-declaration $(shell pkg-config --cflags $(PKGS))
LDLIBS += $(shell pkg-config --libs $(PKGS))

maki-shell: maki-shell.c

install: maki-shell
	install -Dm755 maki-shell $(DESTDIR)$(PREFIX)/bin/maki-shell

clean:
	rm -f maki-shell

.PHONY: install clean

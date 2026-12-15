# Used by Fedora Copr's "make srpm" SCM build method:
#   make -f .copr/Makefile srpm outdir=<dir> spec=<spec>
srpm:
	dnf -y install git cargo rpm-build
	git config --global --add safe.directory '*'
	packaging/rpm/make-srpm.sh "$(outdir)" "$(spec)"

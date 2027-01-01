# RPM spec for RAV PDF (NFR-05.9, NFR-06.5)
# Built via:
#   rpmbuild -bb --define "_topdir $RPM_TOPDIR" --define "app_version $VER" --define "dist_dir $STAGE" packaging/linux/ravpdf.spec

%global _binary_payload w6.gzdio
%global debug_package %{nil}
%define __os_install_post %{nil}

Name:           ravpdf
Version:        %{app_version}
Release:        1
Summary:        Rust-based PDF viewer, editor, forms, and compliance tool
License:        MIT OR Apache-2.0
URL:            https://github.com/Ravi-Wijerathne/rav_pdf
BuildArch:      x86_64
# Disable automatic soname scanning because RPMs are packaged on Ubuntu CI runners.
AutoReqProv:    no
Requires:       glibc, libX11, libxcb, libxkbcommon, fontconfig

%description
RAV PDF is a fast, memory-safe PDF editor written in Rust conforming to
ISO 32000-1 and ISO 32000-2, with a desktop GUI (ravpdf-gui) and headless
CLI (ravpdf).

%install
rm -rf %{buildroot}
install -Dm755 "%{dist_dir}/ravpdf-gui" "%{buildroot}/usr/bin/ravpdf-gui"
install -Dm755 "%{dist_dir}/ravpdf" "%{buildroot}/usr/bin/ravpdf"
install -Dm644 "%{dist_dir}/ravpdf.desktop" "%{buildroot}/usr/share/applications/ravpdf.desktop"
install -Dm644 "%{dist_dir}/org.ravpdf.RavPDF.metainfo.xml" "%{buildroot}/usr/share/metainfo/org.ravpdf.RavPDF.metainfo.xml"
install -Dm644 "%{dist_dir}/ravpdf.png" "%{buildroot}/usr/share/icons/hicolor/256x256/apps/ravpdf.png"
install -Dm644 "%{dist_dir}/README.md" "%{buildroot}/usr/share/doc/ravpdf/README.md"
install -Dm644 "%{dist_dir}/LICENSE-MIT" "%{buildroot}/usr/share/doc/ravpdf/LICENSE-MIT"
install -Dm644 "%{dist_dir}/LICENSE-APACHE" "%{buildroot}/usr/share/doc/ravpdf/LICENSE-APACHE"

%files
/usr/bin/ravpdf-gui
/usr/bin/ravpdf
/usr/share/applications/ravpdf.desktop
/usr/share/metainfo/org.ravpdf.RavPDF.metainfo.xml
/usr/share/icons/hicolor/256x256/apps/ravpdf.png
/usr/share/doc/ravpdf/README.md
/usr/share/doc/ravpdf/LICENSE-MIT
/usr/share/doc/ravpdf/LICENSE-APACHE

%post
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || :
command -v update-mime-database >/dev/null 2>&1 && update-mime-database /usr/share/mime || :
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || :

%postun
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q /usr/share/applications || :
command -v update-mime-database >/dev/null 2>&1 && update-mime-database /usr/share/mime || :
command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || :

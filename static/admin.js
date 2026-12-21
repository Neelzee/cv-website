document.addEventListener("htmx:afterRequest", (e) => {
  const target = e.target.dataset?.clear;

  if (target && e.detail.successful) {
    document.querySelectorAll(target).forEach((input) => (input.value = ""));
  }
});

document.addEventListener("click", (e) => {
  const button = e.target.closest("[data-copy]");

  if (!button) return;

  navigator.clipboard.writeText(button.previousElementSibling.textContent);
  const label = button.textContent;
  button.textContent = "Kopiert!";
  setTimeout(() => (button.textContent = label), 1000);
});

const uploadButtonId = "open-button-upload-modal";
const imageButtonId = "open-button-image-modal";
const closeModalButtonId = "close-button-upload-modal";
const uploadDialogId = "upload-image-modal";
const imageDialogId = "image-modal";

const uploadImageButton = document.getElementById(uploadButtonId);
const closeModalButton = Array.from(document.getElementsByClassName(closeModalButtonId));
const uploadImageDialog = document.getElementById(uploadDialogId)
const imageDialog = document.getElementById(imageDialogId)
const imageButton = document.getElementById(imageButtonId)

if (uploadImageButton === null) {
  console.error("Cant find button with id: " + uploadButtonId);
} else if (uploadImageDialog === null) {
  console.error("Cant find dialog with id: " + uploadDialogId);
} else if (imageDialog === null) {
  console.error("Cant find dialog with id: " + imageDialogId);
} else if (closeModalButton.length === 0) {
  console.error("Cant find button with id: " + closeModalButtonId);
} else if (imageButton === null) {
  console.error("Cant find button with id: " + imageButtonId);
} else {
  closeModalButton.forEach(btn => {
    btn.addEventListener("click", _ => {
      uploadImageDialog.close();
      imageDialog.close();
    });
  });

  imageButton.addEventListener("click", _ => {
    imageDialog.showModal();
  });

  uploadImageButton.addEventListener("click", _ => {
    uploadImageDialog.showModal();
  });

  imageDialog.addEventListener("click", e => {
    if (e.target === imageDialog) imageDialog.close();
  });

  uploadImageDialog.addEventListener("click", e => {
    if (e.target === uploadImageDialog) uploadImageDialog.close();
  });
}

const titleInput = document.getElementById("title");
const slugInput = document.getElementById("slug");

if (titleInput && slugInput) {
  const slugify = (s) =>
    s
      .toLowerCase()
      .replace(/æ/g, "ae")
      .replace(/ø/g, "o")
      .replace(/å/g, "a")
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "");
  let auto = slugInput.value === "";

  titleInput.addEventListener("input", () => {
    if (auto) slugInput.value = slugify(titleInput.value);
  });
  slugInput.addEventListener("input", () => {
    auto = slugInput.value === "";
  });
}

const previewModal = document.getElementById("full-preview-modal");

document.getElementById("open-full-preview")?.addEventListener("click", () => {
  document.querySelector("form.editor").requestSubmit(
    document.getElementById("full-preview-submit"));
  previewModal.showModal();
});
previewModal?.addEventListener("click", (e) => {
  const toggle = e.target.closest("[data-toggle-mobile]");
  if (toggle) {
    toggle.textContent = previewModal.classList.toggle("mobile") ? "Skjerm" : "Mobil";
  } else if (e.target === previewModal || e.target.closest("[data-close]")) previewModal.close();
});

document.getElementById("image-search")?.addEventListener("input", (e) => {
  const q = e.target.value.trim().toLowerCase();
  document.querySelectorAll("#images figure").forEach((fig) => {
    const slug = fig.querySelector("legend")?.textContent.toLowerCase() ?? "";
    fig.style.display = slug.includes(q) ? "" : "none";
  });
});

let previewTimer;
const showPreview = (field) => {
  clearTimeout(previewTimer);
  previewTimer = setTimeout(
    () => htmx.ajax("POST", "/preview", { target: "#preview", swap: "innerHTML", values: { preview: field.value } }),
    300,
  );
};
document.addEventListener("input", (e) => {
  if (e.target.matches("textarea[data-preview]")) showPreview(e.target);
});
document.addEventListener("DOMContentLoaded", () => {
  const first = document.querySelector("textarea[data-preview]");
  if (first) showPreview(first);
});

document.addEventListener("click", (e) => {
  const row = e.target.closest(".page-row");
  if (!row) return;
  if (e.target.closest("[data-page-up]")) {
    const prev = row.previousElementSibling;
    if (prev) row.parentNode.insertBefore(row, prev);
  } else if (e.target.closest("[data-page-down]")) {
    const next = row.nextElementSibling;
    if (next) row.parentNode.insertBefore(next, row);
  } else if (e.target.closest("[data-page-delete]")) {
    if (document.querySelectorAll(".page-row").length > 1) row.remove();
  }
});

const deployed = sessionStorage.getItem("deployed");
if (deployed) {
  sessionStorage.removeItem("deployed");
  dialog("Det er en ny deployment (" + deployed + ")");
}

let commit;
setInterval(async () => {
  try {
    const next = (await (await fetch("/status", { cache: "no-store" })).json()).commit;
    if (commit && next !== commit) {
      sessionStorage.setItem("deployed", next);
      location.reload();
    }
    commit = next;
  } catch {}
}, 30000);

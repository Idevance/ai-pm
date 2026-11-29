<template>
  <span class="product-mark" aria-hidden="true">
    <img
      class="product-mark__glyph"
      src="/brand/cognivance-symbol.svg"
      alt=""
      width="22"
      height="22"
      draggable="false"
    />
  </span>
</template>

<style scoped>
.product-mark {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  width: var(--size-control-sm);
  height: var(--size-control-sm);
  border-radius: var(--radius-sm);
  background: transparent;
}

.product-mark__glyph {
  display: block;
  width: 24px;
  height: 24px;
  object-fit: contain;
}
</style>

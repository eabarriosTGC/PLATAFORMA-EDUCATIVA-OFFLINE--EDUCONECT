# Administración local de bibliotecas (DEV6-009/010)

Python 3.8+; sin paquetes externos. Ejecutar como operador local con permisos sobre la biblioteca. La API HTTP permanece de solo lectura.

```sh
python3 library_admin.py --root ./zim storage
python3 library_admin.py --root ./zim import /media/usb/wikipedia_es.zim --sha256 HASH_VERIFICADO --service-stopped
```

Detener Wiki antes de importar y reiniciarlo después. La opción --service-stopped es una confirmación del operador, no una detección automática. Usar un directorio administrado y una fuente estable, sin modificaciones concurrentes. Obtener SHA-256 de una fuente confiable por separado; el hash no autentica por sí solo la procedencia. Se comprueba cabecera y hash, no estructura completa libzim. Copia en bloques de 1 MiB, reserva provisional de 64 MiB, archivo temporal invisible al inventario, publicación mediante enlace duro sin reemplazo. Requiere filesystem destino con enlaces duros (p. ej. ext4/NTFS); no admite FAT/exFAT como destino. USB fuente puede ser FAT/exFAT. Una interrupción abrupta puede dejar .part; revisar y limpiar manualmente con servicio detenido. No garantiza persistencia de la entrada de directorio ante corte eléctrico. No hay borrado, actualización, interfaz web de escritura ni detección automática USB.
